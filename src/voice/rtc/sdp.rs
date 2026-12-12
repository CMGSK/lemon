use std::collections::HashSet;

use str0m::format::Codec;

/// Summary of an audio/video m-line in a remote SDP offer, used to detect when
/// the SFU reactivates or reassigns an existing MID (which `str0m`'s in-place
/// `update_media` does not refresh `msid`, `remote_pts`, or depayloaders for).
#[derive(Debug, PartialEq, Eq)]
pub(super) struct OfferMediaLine {
    pub mid: String,
    pub receiving: bool,
    pub msid: Option<(String, String)>,
    pub ssrcs: Vec<u32>,
}

pub(super) fn parse_offer_media_lines(sdp: &str) -> Vec<OfferMediaLine> {
    let mut bundle_mids = HashSet::new();
    let mut sections: Vec<Vec<&str>> = Vec::new();
    for raw in sdp.lines() {
        let line = raw.trim_end_matches('\r');
        if line.starts_with("m=") {
            sections.push(vec![line]);
        } else if let Some(sec) = sections.last_mut() {
            sec.push(line);
        } else if let Some(rest) = line.strip_prefix("a=group:BUNDLE") {
            bundle_mids.extend(rest.split_whitespace().map(str::to_owned));
        }
    }

    let mut result = Vec::new();
    for sec in sections {
        let header = sec[0];
        if !header.starts_with("m=audio ") && !header.starts_with("m=video ") {
            continue;
        }
        let port = header.split_whitespace().nth(1).unwrap_or_default();
        let Some(mid) = sec
            .iter()
            .find_map(|l| l.strip_prefix("a=mid:"))
            .map(str::trim)
            .filter(|m| !m.is_empty())
        else {
            continue;
        };
        let rejected = port == "0" && !bundle_mids.contains(mid);

        // RFC 4566 default direction is sendrecv when omitted.
        let mut remote_sends = true;
        for &line in &sec[1..] {
            match line {
                "a=sendrecv" | "a=sendonly" => {
                    remote_sends = true;
                    break;
                }
                "a=recvonly" | "a=inactive" => {
                    remote_sends = false;
                    break;
                }
                _ => {}
            }
        }
        let receiving = !rejected && remote_sends;

        let parse_msid = |value: &str| -> Option<(String, String)> {
            let mut parts = value.split_whitespace();
            let stream_id = parts.next()?;
            if stream_id == "-" {
                return None;
            }
            let track_id = parts.next().unwrap_or_default();
            Some((stream_id.to_owned(), track_id.to_owned()))
        };
        let msid = sec
            .iter()
            .find_map(|l| l.strip_prefix("a=msid:").and_then(parse_msid))
            .or_else(|| {
                sec.iter().find_map(|l| {
                    let rest = l.strip_prefix("a=ssrc:")?;
                    let (_, attr) = rest.split_once(' ')?;
                    attr.strip_prefix("msid:").and_then(parse_msid)
                })
            });

        let mut repair_ssrcs = HashSet::new();
        for &line in &sec[1..] {
            if let Some(rest) = line.strip_prefix("a=ssrc-group:FID ") {
                for tok in rest.split_whitespace().skip(1) {
                    if let Ok(ssrc) = tok.parse::<u32>() {
                        repair_ssrcs.insert(ssrc);
                    }
                }
            }
        }
        let mut ssrcs = Vec::new();
        for &line in &sec[1..] {
            if let Some(rest) = line.strip_prefix("a=ssrc:")
                && let Some(tok) = rest.split_whitespace().next()
                && let Ok(ssrc) = tok.parse::<u32>()
                && !repair_ssrcs.contains(&ssrc)
                && !ssrcs.contains(&ssrc)
            {
                ssrcs.push(ssrc);
            }
        }

        result.push(OfferMediaLine {
            mid: mid.to_owned(),
            receiving,
            msid,
            ssrcs,
        });
    }
    result
}

/// Moves the requested video codec's payload types (and their RTX `apt` pairs)
/// to the front of the `m=video` line for `target_mid` so LiveKit SFU selects
/// that exact codec even when multiple codecs are enabled on the publisher PC.
pub(super) fn prioritize_video_codec_in_sdp(sdp: &str, target_mid: &str, codec: Codec) -> String {
    let want = match codec {
        Codec::H264 => "H264",
        Codec::Vp9 => "VP9",
        Codec::Av1 => "AV1",
        Codec::Vp8 => "VP8",
        Codec::H265 => "H265",
        _ => return sdp.to_owned(),
    };
    let eol = if sdp.contains("\r\n") { "\r\n" } else { "\n" };
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    for line in sdp.split(eol) {
        if line.starts_with("m=") {
            sections.push(vec![line]);
        } else {
            sections.last_mut().unwrap().push(line);
        }
    }

    let mid_line = format!("a=mid:{target_mid}");
    let mut out = String::with_capacity(sdp.len());
    let mut first = true;
    for sec in sections {
        let rewritten_m = if sec.first().is_some_and(|l| l.starts_with("m=video "))
            && sec.iter().any(|&l| l == mid_line)
        {
            rewrite_video_m_line(&sec, want)
        } else {
            None
        };
        for (i, &line) in sec.iter().enumerate() {
            if !first {
                out.push_str(eol);
            }
            first = false;
            match (i, &rewritten_m) {
                (0, Some(m)) => out.push_str(m),
                _ => out.push_str(line),
            }
        }
    }
    out
}

fn rewrite_video_m_line(sec: &[&str], want: &str) -> Option<String> {
    let primary: Vec<&str> = sec
        .iter()
        .filter_map(|l| l.strip_prefix("a=rtpmap:")?.split_once(' '))
        .filter(|(_, enc)| {
            enc.split('/')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(want))
        })
        .map(|(pt, _)| pt)
        .collect();
    if primary.is_empty() {
        return None;
    }

    let mut prioritized: Vec<&str> = Vec::with_capacity(primary.len() * 2);
    for &pt in &primary {
        prioritized.push(pt);
        for l in sec {
            if let Some((rtx_pt, params)) =
                l.strip_prefix("a=fmtp:").and_then(|r| r.split_once(' '))
                && params
                    .split(';')
                    .any(|kv| kv.trim().strip_prefix("apt=") == Some(pt))
            {
                prioritized.push(rtx_pt);
            }
        }
    }

    let parts: Vec<&str> = sec[0].split_whitespace().collect();
    if parts.len() <= 3 {
        return None;
    }
    let mut m = format!("{} {} {}", parts[0], parts[1], parts[2]);
    for &pt in &prioritized {
        if parts[3..].contains(&pt) {
            m.push(' ');
            m.push_str(pt);
        }
    }
    for &pt in &parts[3..] {
        if !prioritized.contains(&pt) {
            m.push(' ');
            m.push_str(pt);
        }
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reused_offer_media_lines_with_msid_and_primary_ssrc() {
        let sdp = "\
v=0\r\n\
a=group:BUNDLE 0 1 2\r\n\
m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n\
a=mid:0\r\n\
a=sendrecv\r\n\
m=video 9 UDP/TLS/RTP/SAVPF 108 109\r\n\
a=mid:1\r\n\
a=ssrc-group:FID 4073239533 775595704\r\n\
a=ssrc:4073239533 cname:PA_1|TR_new\r\n\
a=ssrc:775595704 cname:PA_1|TR_new\r\n\
a=msid:PA_1|TR_new TR_new\r\n\
a=sendrecv\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n\
a=mid:2\r\n\
a=recvonly\r\n\
m=video 0 UDP/TLS/RTP/SAVPF 108\r\n\
a=mid:3\r\n\
a=sendonly\r\n";

        assert_eq!(
            parse_offer_media_lines(sdp),
            vec![
                OfferMediaLine {
                    mid: "1".into(),
                    receiving: true,
                    msid: Some(("PA_1|TR_new".into(), "TR_new".into())),
                    ssrcs: vec![4073239533],
                },
                OfferMediaLine {
                    mid: "2".into(),
                    receiving: false,
                    msid: None,
                    ssrcs: vec![],
                },
                OfferMediaLine {
                    mid: "3".into(),
                    receiving: false,
                    msid: None,
                    ssrcs: vec![],
                },
            ]
        );
    }
}

use str0m::format::Codec;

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

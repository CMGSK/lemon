//! Our own tracks. A rejoin starts a session that knows none of them, so
//! each keeps the request that published it, and callers hold a handle that
//! outlives the session's `Mid`s.

use std::collections::HashMap;

use livekit_protocol as proto;
use str0m::format::Codec;
use str0m::media::{MediaKind, Mid, Pt};

use crate::voice::types::{TrackSid, TrackSource};

/// Stays valid across rejoins until the track is unpublished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublishedTrack(u64);

#[derive(Debug, Clone)]
pub enum TrackRequest {
    Video {
        name: String,
        source: TrackSource,
        codec: Codec,
        width: u32,
        height: u32,
        max_bitrate: u32,
        stream: String,
    },
    Audio {
        name: String,
        source: TrackSource,
        red: bool,
        stream: String,
    },
}

impl TrackRequest {
    pub fn kind(&self) -> MediaKind {
        match self {
            Self::Video { .. } => MediaKind::Video,
            Self::Audio { .. } => MediaKind::Audio,
        }
    }

    pub fn codec(&self) -> Codec {
        match self {
            Self::Video { codec, .. } => *codec,
            Self::Audio { .. } => Codec::Opus,
        }
    }

    pub fn stream(&self) -> &str {
        match self {
            Self::Video { stream, .. } | Self::Audio { stream, .. } => stream,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Video { name, .. } | Self::Audio { name, .. } => name,
        }
    }

    pub fn add_track(&self, cid: &str, muted: bool, encrypted: bool) -> proto::AddTrackRequest {
        let encryption = if encrypted {
            proto::encryption::Type::Gcm
        } else {
            proto::encryption::Type::None
        } as i32;
        match self {
            Self::Video {
                name,
                source,
                codec,
                width,
                height,
                max_bitrate,
                stream,
            } => proto::AddTrackRequest {
                cid: cid.to_owned(),
                name: name.clone(),
                r#type: proto::TrackType::Video as i32,
                width: *width,
                height: *height,
                muted,
                source: proto::TrackSource::from(*source) as i32,
                layers: vec![proto::VideoLayer {
                    quality: proto::VideoQuality::High as i32,
                    width: *width,
                    height: *height,
                    bitrate: *max_bitrate,
                    ssrc: 0,
                    ..Default::default()
                }],
                simulcast_codecs: vec![proto::SimulcastCodec {
                    codec: codec.to_string().to_ascii_lowercase(),
                    cid: cid.to_owned(),
                    ..Default::default()
                }],
                encryption,
                stream: stream.clone(),
                ..Default::default()
            },
            Self::Audio {
                name,
                source,
                red,
                stream,
            } => proto::AddTrackRequest {
                cid: cid.to_owned(),
                name: name.clone(),
                r#type: proto::TrackType::Audio as i32,
                muted,
                disable_red: !red,
                source: proto::TrackSource::from(*source) as i32,
                encryption,
                stream: stream.clone(),
                ..Default::default()
            },
        }
    }
}

/// Where the current session takes a track's frames.
#[derive(Debug, Clone)]
pub struct Route {
    pub sid: TrackSid,
    pub info: proto::TrackInfo,
    pub mid: Mid,
    pub pt: Pt,
}

#[derive(Debug, Clone)]
pub struct Unrouted {
    pub track: PublishedTrack,
    pub request: TrackRequest,
    pub muted: bool,
}

impl Unrouted {
    /// LiveKit matches a session's `AddTrack` to its `TrackPublished` by cid.
    pub fn cid(&self) -> String {
        cid(self.track, &self.request)
    }
}

pub fn cid(track: PublishedTrack, request: &TrackRequest) -> String {
    let prefix = match request.kind() {
        MediaKind::Video => "vid",
        MediaKind::Audio => "aud",
    };
    format!("{prefix}-{}", track.0)
}

struct Entry {
    request: TrackRequest,
    muted: bool,
    /// `None` from a rejoin until the new session publishes it again.
    route: Option<Route>,
}

#[derive(Default)]
pub struct Publications {
    next: u64,
    tracks: HashMap<PublishedTrack, Entry>,
}

impl Publications {
    pub fn reserve(&mut self) -> PublishedTrack {
        self.next += 1;
        PublishedTrack(self.next)
    }

    pub fn insert(
        &mut self,
        track: PublishedTrack,
        request: TrackRequest,
        route: Route,
        muted: bool,
    ) {
        self.tracks.insert(
            track,
            Entry {
                request,
                muted,
                route: Some(route),
            },
        );
    }

    pub fn route(&self, track: PublishedTrack) -> Option<(&Route, Codec)> {
        let entry = self.tracks.get(&track)?;
        Some((entry.route.as_ref()?, entry.request.codec()))
    }

    /// The route the track still holds in this session, if any.
    pub fn remove(&mut self, track: PublishedTrack) -> Option<Route> {
        self.tracks.remove(&track)?.route
    }

    /// The sid to tell LiveKit about, while the track is in this session.
    pub fn set_muted(&mut self, track: PublishedTrack, muted: bool) -> Option<TrackSid> {
        let entry = self.tracks.get_mut(&track)?;
        entry.muted = muted;
        Some(entry.route.as_ref()?.sid.clone())
    }

    pub fn snapshot(&self) -> Vec<proto::TrackPublishedResponse> {
        self.tracks
            .iter()
            .filter_map(|(track, entry)| {
                let mut info = entry.route.as_ref()?.info.clone();
                info.muted = entry.muted;
                Some(proto::TrackPublishedResponse {
                    cid: cid(*track, &entry.request),
                    track: Some(info),
                })
            })
            .collect()
    }

    pub fn by_mid(&self, mid: Mid) -> Option<PublishedTrack> {
        self.tracks
            .iter()
            .find(|(_, entry)| entry.route.as_ref().is_some_and(|route| route.mid == mid))
            .map(|(track, _)| *track)
    }

    /// Forgets the old session's routes and lists what to publish again.
    pub fn unroute_all(&mut self) -> Vec<Unrouted> {
        self.tracks
            .iter_mut()
            .map(|(track, entry)| {
                entry.route = None;
                Unrouted {
                    track: *track,
                    request: entry.request.clone(),
                    muted: entry.muted,
                }
            })
            .collect()
    }

    /// Hands the route back when the track was unpublished meanwhile.
    pub fn reroute(&mut self, track: PublishedTrack, route: Route) -> Option<Route> {
        match self.tracks.get_mut(&track) {
            Some(entry) => {
                entry.route = Some(route);
                None
            }
            None => Some(route),
        }
    }
}

mod binary;
mod case;
mod codecs;
mod compare;
mod execute;
mod profile;
mod record;
mod window;

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::Value;

use binary::{Binary, Build};
use case::Case;
use compare::numbers;
use record::Recorder;

pub use compare::compare;
pub use profile::{profile, profile_app};

pub struct Benchmark {
    pub name: &'static str,
    pub about: &'static str,
    code: Code,
}

enum Code {
    Test {
        package: &'static str,
        module: &'static str,
    },
    Codecs,
    Window,
}

const fn test(
    name: &'static str,
    package: &'static str,
    module: &'static str,
    about: &'static str,
) -> Benchmark {
    Benchmark {
        name,
        about,
        code: Code::Test { package, module },
    }
}

pub const BENCHMARKS: &[Benchmark] = &[
    test(
        "startup",
        "lemon",
        "bench",
        "opening the disk cache and loading fonts",
    ),
    test(
        "channel-list",
        "lemon",
        "channel_list::bench",
        "a server with 300 channels and people in voice",
    ),
    test(
        "timeline",
        "lemon",
        "chat::bench",
        "5 000 messages under live traffic",
    ),
    test(
        "inline-video",
        "lemon",
        "media::player::bench",
        "a 1080p60 clip playing in chat",
    ),
    test(
        "images",
        "lemon",
        "media::image_client::bench",
        "the picture caches",
    ),
    test(
        "members",
        "lemon",
        "members::member_directory::bench",
        "memory held for 50 000 members",
    ),
    test(
        "login",
        "lemon",
        "auth::login::stage::bench",
        "drawing the sign-in backdrop",
    ),
    test(
        "stream-video",
        "lemon",
        "stream::video::bench",
        "drawing a 1080p stream without a GPU surface",
    ),
    test(
        "text",
        "lemon-components",
        "text::bench",
        "chat text with emoji, links and mentions",
    ),
    test(
        "markup",
        "lemon-components",
        "markup::bench",
        "hostile Markdown",
    ),
    test(
        "gateway",
        "fluxer-client",
        "gateway::bench",
        "parsing what the gateway sends",
    ),
    test(
        "encryption",
        "lemon-voice",
        "rtc::e2ee::bench",
        "encrypting and decrypting video frames",
    ),
    test(
        "opus",
        "lemon-voice",
        "audio::opus::bench",
        "encoding a microphone and decoding 15 speakers",
    ),
    test(
        "audio",
        "lemon-voice",
        "audio::denoise::bench",
        "noise removal, the mixer and audio routing",
    ),
    test(
        "pixels",
        "lemon-video",
        "bench",
        "converting captured frames",
    ),
    test(
        "decoding",
        "lemon-video",
        "codec::bench",
        "decode latency of a 60 fps stream",
    ),
    Benchmark {
        name: "codecs",
        about: "a whole screen share per encoder and decoder, needs livekit-server and a GPU",
        code: Code::Codecs,
    },
    Benchmark {
        name: "window",
        about: "frame pacing of a call window, needs gamescope",
        code: Code::Window,
    },
];

impl Benchmark {
    fn plan(&self, build: Build) -> Result<(Binary, Vec<Case>)> {
        match self.code {
            Code::Test { package, module } => {
                let binary = Binary::tests(package, build)?;
                let case = Case::test(&binary, module)?;
                Ok((binary, vec![case]))
            }
            Code::Codecs => codecs::plan(build),
            Code::Window => window::plan(build),
        }
    }
}

pub fn run(benchmark: &Benchmark, runs: usize, folder: &Path) -> Result<()> {
    let mut recorder = Recorder::new(&folder.join(format!("{}.jsonl", benchmark.name)))?;
    let (binary, mut cases) = benchmark.plan(Build::Release)?;
    for run in 1..=runs {
        for case in &mut cases {
            let title = [benchmark.name, &case.label].join(" ");
            let title = title.trim_end();
            let result = case.run().with_context(|| format!("{title}, run {run}"))?;
            println!("{title}, run {run}: {}", summary(&result));
            recorder.add(&binary, &case.label, run, result)?;
        }
    }
    println!("saved to {}", recorder.path().display());
    Ok(())
}

fn summary(result: &Value) -> String {
    let fields: Vec<String> = numbers(result)
        .iter()
        .map(|(field, value)| format!("{field} {value}"))
        .collect();
    fields.join(" | ")
}

use anyhow::{Result, ensure};
use serde_json::Value;

use super::binary::{Binary, Build};
use super::case::Case;

const SOFTWARE_ENCODER: &[&str] = &["LK_DISABLE_VAAPI_ENCODER", "LK_DISABLE_NVENC"];
const SOFTWARE_DECODER: &[&str] = &["LK_DISABLE_VAAPI_DECODER", "LK_DISABLE_NVDEC"];
const READBACK: &[&str] = &["LK_VAAPI_NO_DMABUF"];

#[derive(Clone, Copy)]
struct Setup {
    name: &'static str,
    encoder: &'static str,
    switches: &'static [&'static str],
    gpu_encodes: bool,
    gpu_decodes: bool,
}

const SETUPS: [Setup; 8] = [
    Setup::new("h264 gpu-enc gpu-dec", "h264-gpu", &[], true, true),
    Setup::new("h264 cpu-enc gpu-dec", "h264-cpu", &[], false, true),
    Setup::new("av1 gpu-enc gpu-dec", "av1", &[], true, true),
    Setup::new("av1 cpu-enc gpu-dec", "av1", SOFTWARE_ENCODER, false, true),
    Setup::new(
        "h264 gpu-enc gpu-dec-readback",
        "h264-gpu",
        READBACK,
        true,
        true,
    ),
    Setup::new("av1 gpu-enc gpu-dec-readback", "av1", READBACK, true, true),
    Setup::new(
        "h264 gpu-enc cpu-dec",
        "h264-gpu",
        SOFTWARE_DECODER,
        true,
        false,
    ),
    Setup::new("av1 gpu-enc cpu-dec", "av1", SOFTWARE_DECODER, true, false),
];

pub fn plan(build: Build) -> Result<(Binary, Vec<Case>)> {
    let binary = Binary::tests("lemon-voice", build)?;
    let cases = [1080, 1440]
        .into_iter()
        .flat_map(|height| SETUPS.map(|setup| (height, setup)))
        .map(|(height, setup)| {
            let mut vars = vec![
                ("LEMON_BENCH_HEIGHT", height.to_string()),
                ("LEMON_BENCH_ENCODER", setup.encoder.to_owned()),
            ];
            vars.extend(
                setup
                    .switches
                    .iter()
                    .map(|&switch| (switch, "1".to_owned())),
            );
            let case = Case::test(&binary, "live_tests::bench")?;
            Ok(case
                .labelled(format!("{} {height}p", setup.name))
                .envs(&vars)
                .checked(move |result| setup.check(result)))
        })
        .collect::<Result<_>>()?;
    Ok((binary, cases))
}

impl Setup {
    const fn new(
        name: &'static str,
        encoder: &'static str,
        switches: &'static [&'static str],
        gpu_encodes: bool,
        gpu_decodes: bool,
    ) -> Self {
        Self {
            name,
            encoder,
            switches,
            gpu_encodes,
            gpu_decodes,
        }
    }

    fn check(&self, result: &Value) -> Result<()> {
        let (encode, decode) = (&result["encode"], &result["decode"]);
        let runs = |value: &Value| value.as_f64().is_some_and(|value| value > 0.);
        ensure!(
            runs(&result["shown_fps"]) && runs(&encode["fps"]) && runs(&decode["samples"]),
            "no video came through: {result}"
        );
        ensure!(
            decode["decode_ms"].is_number() && decode["dmabuf"].is_boolean(),
            "the decoder reported nothing: {result}"
        );
        let encoder = encode["implementation"].as_str().unwrap_or_default();
        let gpu_encoded = encoder.starts_with("NVENC ") || encoder.starts_with("VAAPI ");
        let read_back = self.switches == READBACK;
        ensure!(
            gpu_encoded == self.gpu_encodes
                && decode["hardware"] == self.gpu_decodes
                && !(read_back && decode["dmabuf"] == true),
            "another encoder or decoder was used: {result}"
        );
        Ok(())
    }
}

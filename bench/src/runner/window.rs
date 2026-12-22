use std::process::Command;

use anyhow::Result;

use super::binary::{Binary, Build};
use super::case::Case;

const SCREEN: &[&str] = &[
    "--backend",
    "headless",
    "--expose-wayland",
    "-W",
    "1920",
    "-H",
    "1080",
    "-w",
    "1920",
    "-h",
    "1080",
    "-r",
    "60",
];

pub fn plan(build: Build) -> Result<(Binary, Vec<Case>)> {
    let binary = Binary::example("window", build)?;
    let cases = [1080, 1440]
        .into_iter()
        .flat_map(|height| ["image", "hidden"].map(|path| (height, path)))
        .map(|(height, path)| {
            let mut command = Command::new("gamescope");
            command.args(SCREEN).args(["--", "env", "-u", "DISPLAY"]);
            command.arg(&binary.path);
            Case::new(format!("{path} {height}p"), command).envs(&[
                ("LEMON_BENCH_PATH", path.to_owned()),
                ("LEMON_BENCH_HEIGHT", height.to_string()),
            ])
        })
        .collect();
    Ok((binary, cases))
}

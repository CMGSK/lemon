use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

pub struct Binary {
    pub path: PathBuf,
    pub digest: String,
}

impl Binary {
    pub fn tests(package: &str) -> Result<Self> {
        let target = if package == "lemon" {
            ["--bin", "lemon"].as_slice()
        } else {
            &["--lib"]
        };
        Self::build(&[&["test", "--no-run", "-p", package], target].concat())
    }

    pub fn example(name: &str) -> Result<Self> {
        Self::build(&["build", "-p", "lemon-bench", "--example", name])
    }

    fn build(args: &[&str]) -> Result<Self> {
        let output = Command::new(env!("CARGO"))
            .args(args)
            .args(["--release", "--locked"])
            .arg("--message-format=json-render-diagnostics")
            .stderr(Stdio::inherit())
            .output()
            .context("run cargo")?;
        ensure!(output.status.success(), "the build failed");
        let path: PathBuf = output
            .stdout
            .split(|&byte| byte == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
            .next_back()
            .context("cargo built nothing to run")?;
        let digest = Sha256::digest(std::fs::read(&path)?);
        let digest = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(Self { path, digest })
    }
}

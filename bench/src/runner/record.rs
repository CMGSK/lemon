use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};

use super::binary::Binary;

pub struct Recorder {
    path: PathBuf,
    revision: String,
    file: Option<File>,
}

impl Recorder {
    pub fn new(path: &Path) -> Result<Self> {
        ensure!(
            !path.exists(),
            "{} holds an earlier result. Move it or pass another folder with --out.",
            path.display()
        );
        Ok(Self {
            path: path.to_owned(),
            revision: revision()?,
            file: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn add(
        &mut self,
        binary: &Binary,
        label: &str,
        run: usize,
        mut result: Value,
    ) -> Result<()> {
        result["schema"] = json!(3);
        result["binary_sha256"] = json!(binary.digest);
        result["revision"] = json!(self.revision);
        result["run"] = json!(run);
        if !label.is_empty() {
            result["label"] = json!(label);
        }
        writeln!(self.file()?, "{result}")?;
        Ok(())
    }

    fn file(&mut self) -> Result<&mut File> {
        if self.file.is_none() {
            if let Some(folder) = self.path.parent() {
                fs::create_dir_all(folder)?;
            }
            self.file = Some(File::create_new(&self.path)?);
        }
        self.file.as_mut().context("no file")
    }
}

fn revision() -> Result<String> {
    let head = git(&["rev-parse", "HEAD"])?;
    let changed = !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    Ok(if changed { head + "-dirty" } else { head })
}

fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git").args(args).output()?;
    ensure!(output.status.success(), "git {} failed", args.join(" "));
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

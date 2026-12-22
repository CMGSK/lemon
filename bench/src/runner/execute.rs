use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use lemon_bench::MARKER;
use serde_json::{Map, Value};

const LIMIT: Duration = Duration::from_secs(180);

pub fn execute(command: &mut Command) -> Result<Value> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("start {}", command.get_program().display()))?;
    let output = collect(child.stdout.take().context("no output")?);
    let errors = collect(child.stderr.take().context("no error output")?);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > LIMIT {
            child.kill()?;
            child.wait()?;
            bail!("still running after {} s", LIMIT.as_secs());
        }
        thread::sleep(Duration::from_millis(20));
    };
    let output = output.join().expect("the reader never panics")?;
    let errors = errors.join().expect("the reader never panics")?;
    ensure!(status.success(), "it failed ({status}):\n{output}{errors}");
    let fields = results(&output)?;
    ensure!(!fields.is_empty(), "it reported nothing:\n{output}{errors}");
    Ok(Value::Object(fields))
}

fn collect(mut pipe: impl Read + Send + 'static) -> JoinHandle<io::Result<String>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    })
}

fn results(output: &str) -> Result<Map<String, Value>> {
    let mut fields = Map::new();
    for line in output.lines() {
        if let Some((_, result)) = line.split_once(MARKER) {
            fields.extend(serde_json::from_str::<Map<String, Value>>(result)?);
        }
    }
    Ok(fields)
}

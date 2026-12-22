use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, ensure};

use super::Benchmark;
use super::binary::{Binary, Build};

const ENOUGH_SECONDS: f64 = 5.;
const MOST_REPEATS: f64 = 200.;

pub fn profile_app() -> Result<()> {
    can_record()?;
    let app = Binary::app(Build::Profiling)?;
    println!("Use Lemon, then close it. Its profile opens in the browser.");
    record("app", 1, &Command::new(app.path))
}

pub fn profile(benchmark: &Benchmark) -> Result<()> {
    can_record()?;
    let (_, cases) = benchmark.plan(Build::Profiling)?;
    let mut case = cases.into_iter().next().context("nothing to profile")?;
    let start = Instant::now();
    case.run()?;
    let repeats = (ENOUGH_SECONDS / start.elapsed().as_secs_f64()).clamp(1., MOST_REPEATS);
    record(benchmark.name, repeats.ceil() as u32, case.command())
}

fn can_record() -> Result<()> {
    let level = fs::read_to_string("/proc/sys/kernel/perf_event_paranoid")?;
    ensure!(
        level.trim().parse::<i32>()? <= 1,
        "Linux does not allow recording yet. Allow it until the next restart with:\n\n    \
         sudo sysctl kernel.perf_event_paranoid=1 kernel.perf_event_mlock_kb=2048\n"
    );
    Ok(())
}

fn record(name: &str, repeats: u32, command: &Command) -> Result<()> {
    let folder = PathBuf::from("target/profiles");
    fs::create_dir_all(&folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let file = folder.join(format!("{name}-{now}.json.gz"));
    println!(
        "Saving to {}. Press Ctrl+C when done looking at it.",
        fs::canonicalize(&folder)?
            .join(file.file_name().unwrap_or_default())
            .display()
    );
    let status = Command::new("samply")
        .args(["record", "--unstable-presymbolicate", "--reuse-threads"])
        .args(["--iteration-count", &repeats.to_string()])
        .arg("--output")
        .arg(&file)
        .arg("--")
        .arg(command.get_program())
        .args(command.get_args())
        .envs(
            command
                .get_envs()
                .filter_map(|(key, value)| Some((key, value?))),
        )
        .status()
        .context("start samply, which is in `nix develop`")?;
    ensure!(file.exists(), "samply saved nothing ({status})");
    Ok(())
}

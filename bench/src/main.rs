mod runner;

use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};

use runner::{BENCHMARKS, Benchmark, compare, run};

const USAGE: &str = "\
cargo benchmark                              list the benchmarks
cargo benchmark run <name>... [options]      run some, or `all`
    --runs <count>                           how often, 3 if left out
    --out <folder>                           where results go, target/bench if left out
cargo benchmark compare <before> <after>     compare two result files";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["list"] => list(),
        ["run", rest @ ..] => run_named(rest)?,
        ["compare", before, after] => compare(Path::new(before), Path::new(after))?,
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

fn list() {
    println!("{USAGE}\n");
    for benchmark in BENCHMARKS {
        println!("{:<14} {}", benchmark.name, benchmark.about);
    }
}

fn run_named(args: &[&str]) -> Result<()> {
    let mut chosen: Vec<&Benchmark> = Vec::new();
    let mut runs = 3;
    let mut folder = PathBuf::from("target/bench");
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match (arg, args.as_slice().first()) {
            ("--runs", Some(count)) => runs = count.parse()?,
            ("--out", Some(path)) => folder = path.into(),
            ("all", _) => {
                chosen = BENCHMARKS.iter().collect();
                continue;
            }
            (name, _) => {
                let Some(benchmark) = BENCHMARKS.iter().find(|known| known.name == name) else {
                    bail!("There is no benchmark `{name}`.\n\n{USAGE}");
                };
                chosen.push(benchmark);
                continue;
            }
        }
        args.next();
    }
    ensure!(!chosen.is_empty() && runs > 0, "{USAGE}");
    for benchmark in chosen {
        run(benchmark, runs, &folder)?;
    }
    Ok(())
}

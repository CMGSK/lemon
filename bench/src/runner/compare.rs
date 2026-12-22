use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result};
use lemon_bench::MARKER;
use serde_json::Value;

const ABOUT_THE_RUN: [&str; 2] = ["schema", "run"];

type Medians = BTreeMap<(String, String), f64>;

pub fn compare(before: &Path, after: &Path) -> Result<()> {
    let (before, after) = (medians(before)?, medians(after)?);
    println!(
        "{:<56} {:>12} {:>12} {:>9}",
        "median", "before", "after", "change"
    );
    for (key, was) in &before {
        let (label, field) = key;
        let name = format!("{label} {field}");
        let name = name.trim_start();
        let Some(now) = after.get(key) else {
            println!("{name:<56} {was:>12.3} {:>12} {:>9}", "-", "-");
            continue;
        };
        let change = if *was == 0. {
            "-".to_owned()
        } else {
            format!("{:+.1}%", (now - was) / was * 100.)
        };
        println!("{name:<56} {was:>12.3} {now:>12.3} {change:>9}");
    }
    Ok(())
}

pub fn numbers(result: &Value) -> Vec<(String, f64)> {
    let mut found = Vec::new();
    collect("", result, &mut found);
    found
}

fn collect(at: &str, value: &Value, found: &mut Vec<(String, f64)>) {
    if let Some(number) = value.as_f64() {
        found.push((at.to_owned(), number));
    }
    for (field, value) in value.as_object().into_iter().flatten() {
        let dot = if at.is_empty() { "" } else { "." };
        collect(&format!("{at}{dot}{field}"), value, found);
    }
}

fn medians(path: &Path) -> Result<Medians> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    grouped_medians(&text).with_context(|| path.display().to_string())
}

fn grouped_medians(text: &str) -> Result<Medians> {
    let mut runs: BTreeMap<_, Vec<f64>> = BTreeMap::new();
    for line in text.lines() {
        let result: Value = serde_json::from_str(line.strip_prefix(MARKER).unwrap_or(line))?;
        let label = result["label"].as_str().unwrap_or_default();
        for (field, number) in numbers(&result) {
            if !ABOUT_THE_RUN.contains(&field.as_str()) {
                runs.entry((label.to_owned(), field))
                    .or_default()
                    .push(number);
            }
        }
    }
    let middle = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    Ok(runs
        .into_iter()
        .map(|(key, values)| (key, middle(values)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::grouped_medians;

    #[test]
    fn each_label_gets_its_own_median() {
        let text = r#"BENCH {"label":"a","encode":{"fps":1.0},"run":1}
{"label":"b","encode":{"fps":50.0},"run":1}
{"label":"a","encode":{"fps":9.0},"run":2}
{"label":"a","encode":{"fps":2.0},"run":3}"#;
        let medians = grouped_medians(text).unwrap();
        let shown: Vec<_> = medians
            .iter()
            .map(|((label, field), value)| (label.as_str(), field.as_str(), *value))
            .collect();
        assert_eq!(shown, [("a", "encode.fps", 2.0), ("b", "encode.fps", 50.0)]);
    }
}

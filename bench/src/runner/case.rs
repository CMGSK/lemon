use std::process::Command;

use anyhow::{Result, ensure};
use serde_json::Value;

use super::binary::Binary;
use super::execute::execute;

type Check = Box<dyn Fn(&Value) -> Result<()>>;

pub struct Case {
    pub label: String,
    command: Command,
    check: Option<Check>,
}

impl Case {
    pub fn new(label: String, command: Command) -> Self {
        Self {
            label,
            command,
            check: None,
        }
    }

    pub fn test(binary: &Binary, module: &str) -> Result<Self> {
        let mut command = Command::new(&binary.path);
        command.args(["--ignored", "--nocapture", "--test-threads=1", "--exact"]);
        command.args(tests_in(binary, module)?);
        Ok(Self::new(String::new(), command))
    }

    pub fn labelled(mut self, label: String) -> Self {
        self.label = label;
        self
    }

    pub fn envs(mut self, vars: &[(&str, String)]) -> Self {
        self.command
            .envs(vars.iter().map(|(key, value)| (key, value)));
        self
    }

    pub fn checked(mut self, check: impl Fn(&Value) -> Result<()> + 'static) -> Self {
        self.check = Some(Box::new(check));
        self
    }

    pub fn command(&self) -> &Command {
        &self.command
    }

    pub fn run(&mut self) -> Result<Value> {
        let result = execute(&mut self.command)?;
        if let Some(check) = &self.check {
            check(&result)?;
        }
        Ok(result)
    }
}

fn tests_in(binary: &Binary, module: &str) -> Result<Vec<String>> {
    let output = Command::new(&binary.path)
        .args(["--list", "--ignored", "--format=terse"])
        .output()?;
    let tests: Vec<String> = String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|test| test.rsplit_once("::").is_some_and(|(at, _)| at == module))
        .map(str::to_owned)
        .collect();
    ensure!(!tests.is_empty(), "no benchmark in `{module}`");
    Ok(tests)
}

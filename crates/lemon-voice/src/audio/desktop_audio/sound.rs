use lemon_video::WindowApp;

use crate::audio::io::VOICE_PLAYBACK;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SharedSound {
    #[default]
    AllButVoices,
    App(WindowApp),
}

impl SharedSound {
    pub fn carries(&self, name: Option<&str>, process: Option<u32>) -> bool {
        if name == Some(VOICE_PLAYBACK) {
            return false;
        }
        match self {
            Self::AllButVoices => true,
            Self::App(app) => process.is_some_and(|process| belongs(process, app, parent)),
        }
    }
}

fn belongs(process: u32, app: &WindowApp, parent: impl Fn(u32) -> Option<u32>) -> bool {
    std::iter::successors(Some(process), |&process| parent(process))
        .find(|process| *process == app.process || app.others.contains(process))
        == Some(app.process)
}

fn parent(process: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    let (_, after_name) = stat.rsplit_once(") ")?;
    after_name.split(' ').nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_process_belongs_to_the_nearest_app_with_a_window() {
        let parent = |process| match process {
            30 => Some(20),
            20 => Some(10),
            40 => Some(10),
            10 => Some(1),
            _ => None,
        };
        let launcher = WindowApp {
            process: 10,
            others: HashSet::from([20]),
        };
        let game = WindowApp {
            process: 20,
            others: HashSet::from([10]),
        };
        for (process, of_launcher, of_game) in [
            (10, true, false),
            (40, true, false),
            (20, false, true),
            (30, false, true),
            (50, false, false),
        ] {
            assert_eq!(
                belongs(process, &launcher, parent),
                of_launcher,
                "{process}"
            );
            assert_eq!(belongs(process, &game, parent), of_game, "{process}");
        }
    }

    #[test]
    fn a_child_process_is_traced_to_its_parent() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let app = SharedSound::App(WindowApp {
            process: std::process::id(),
            others: HashSet::new(),
        });
        let carried = app.carries(None, Some(child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(carried);
        assert!(!app.carries(None, Some(1)));
        assert!(!app.carries(None, None));
    }
}

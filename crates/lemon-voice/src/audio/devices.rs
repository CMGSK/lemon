use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use pipewire as pw;
use pw::types::ObjectType;

use super::error::AudioError;
use super::node::{AudioNode, Direction};

#[derive(Default, Clone, Debug)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

impl AudioDevices {
    pub fn list() -> Result<Self, AudioError> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        let registry = core.get_registry_rc()?;

        let inputs: Rc<RefCell<Vec<String>>> = Rc::default();
        let outputs: Rc<RefCell<Vec<String>>> = Rc::default();

        let _reg_listener = registry
            .add_listener_local()
            .global({
                let (inputs, outputs) = (inputs.clone(), outputs.clone());
                move |global| {
                    if global.type_ != ObjectType::Node {
                        return;
                    }
                    let Some(props) = global.props else {
                        return;
                    };
                    let Some(node) = AudioNode::from_props(props) else {
                        return;
                    };
                    let devices = match node.direction {
                        Direction::Input => &inputs,
                        Direction::Output => &outputs,
                    };
                    if !node.label.is_empty() {
                        devices.borrow_mut().push(node.label.to_owned());
                    }
                }
            })
            .register();

        let sync_seq = core.sync(0)?;
        let _core_listener = core
            .add_listener_local()
            .done({
                let mainloop = mainloop.clone();
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && seq == sync_seq {
                        mainloop.quit();
                    }
                }
            })
            .register();

        mainloop.run();

        let raw_inputs = inputs.borrow().clone();
        let raw_outputs = outputs.borrow().clone();
        Ok(Self {
            inputs: dedup(raw_inputs),
            outputs: dedup(raw_outputs),
        })
    }
}

fn dedup(devices: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    devices
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_each_device_once() {
        let devices = ["Speakers", "Headset", "Headset"]
            .into_iter()
            .map(str::to_owned);
        assert_eq!(dedup(devices), ["Speakers", "Headset"]);
    }
}

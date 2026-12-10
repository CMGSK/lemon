//! Audio input/output device enumeration directly via PipeWire.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use pipewire as pw;
use pw::types::ObjectType;

/// The names of the devices that can be chosen in Voice Settings.
#[derive(Default, Clone, Debug)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

impl AudioDevices {
    /// Queries PipeWire for all `Audio/Source` and `Audio/Sink` nodes.
    pub fn list() -> Result<Self, String> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
        let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| e.to_string())?;
        let core = context.connect_rc(None).map_err(|e| e.to_string())?;
        let registry = core.get_registry_rc().map_err(|e| e.to_string())?;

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
                    let class = props.get("media.class").unwrap_or_default();
                    let label = props
                        .get("node.description")
                        .or_else(|| props.get("node.nick"))
                        .or_else(|| props.get("node.name"))
                        .unwrap_or_default();
                    if label.is_empty() {
                        return;
                    }
                    match class {
                        "Audio/Source" | "Audio/Source/Virtual" => {
                            inputs.borrow_mut().push(label.to_owned());
                        }
                        "Audio/Sink" | "Audio/Sink/Virtual" => {
                            outputs.borrow_mut().push(label.to_owned());
                        }
                        _ => {}
                    }
                }
            })
            .register();

        let sync_seq = core.sync(0).map_err(|e| e.to_string())?;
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

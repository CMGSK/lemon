//! PipeWire main loop and device switching. Stream callbacks keep only their endpoint.
use super::{ActiveStream, Endpoints, MicFrame, microphone::open_mic_stream, open_playout_stream};
use crate::voice::lifecycle::Worker;
use pipewire::{self as pw, types::ObjectType};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tokio::sync::mpsc;
enum Control {
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    Stop,
}

pub(super) struct DeviceManager {
    _worker: Worker,
    control: pw::channel::Sender<Control>,
}
impl DeviceManager {
    pub(super) fn start(
        capture_mic: bool,
        input_device: Option<String>,
        output_device: Option<String>,
        shared: Endpoints,
        mic_tx: mpsc::Sender<MicFrame>,
    ) -> Result<Self, String> {
        let (control, control_rx) = pw::channel::channel();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();

        let thread = std::thread::Builder::new()
            .name("lemon-pipewire-audio".into())
            .spawn(move || {
                run_audio_thread(
                    capture_mic,
                    input_device,
                    output_device,
                    shared,
                    mic_tx,
                    control_rx,
                    ready_tx,
                );
            })
            .map_err(|e| e.to_string())?;

        let worker = Worker::new(thread);
        ready_rx
            .recv()
            .map_err(|_| "PipeWire audio thread exited early".to_owned())??;

        Ok(Self {
            control,
            _worker: worker,
        })
    }
    pub fn set_input_device(&self, device: Option<String>) {
        let _ = self.control.send(Control::SetInputDevice(device));
    }

    pub fn set_output_device(&self, device: Option<String>) {
        let _ = self.control.send(Control::SetOutputDevice(device));
    }
}
impl Drop for DeviceManager {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
    }
}

/// Maps human-readable device labels (`node.description` / `node.nick`) to PipeWire `node.name`.
#[derive(Default)]
struct DeviceLookup {
    inputs: HashMap<String, String>,
    outputs: HashMap<String, String>,
}

impl DeviceLookup {
    fn resolve_input(&self, label: Option<&str>) -> Option<String> {
        let label = label?;
        self.inputs
            .get(label)
            .cloned()
            .or_else(|| Some(label.to_owned()))
    }

    fn resolve_output(&self, label: Option<&str>) -> Option<String> {
        let label = label?;
        self.outputs
            .get(label)
            .cloned()
            .or_else(|| Some(label.to_owned()))
    }
}

fn run_audio_thread(
    capture_mic: bool,
    input_device: Option<String>,
    output_device: Option<String>,
    shared: Endpoints,
    mic_tx: mpsc::Sender<MicFrame>,
    control_rx: pw::channel::Receiver<Control>,
    ready_tx: std::sync::mpsc::Sender<Result<(), String>>,
) {
    pw::init();
    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(m) => m,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let context = match pw::context::ContextRc::new(&mainloop, None) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let core = match context.connect_rc(None) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let registry = match core.get_registry_rc() {
        Ok(r) => r,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };

    let lookup = Rc::new(RefCell::new(DeviceLookup::default()));
    let _reg_listener = registry
        .add_listener_local()
        .global({
            let lookup = lookup.clone();
            move |global| {
                if global.type_ != ObjectType::Node {
                    return;
                }
                let Some(props) = global.props else {
                    return;
                };
                let class = props.get("media.class").unwrap_or_default();
                let Some(name) = props.get("node.name") else {
                    return;
                };
                let label = props
                    .get("node.description")
                    .or_else(|| props.get("node.nick"))
                    .unwrap_or(name);
                let mut map = lookup.borrow_mut();
                match class {
                    "Audio/Source" | "Audio/Source/Virtual" => {
                        map.inputs.insert(label.to_owned(), name.to_owned());
                    }
                    "Audio/Sink" | "Audio/Sink/Virtual" => {
                        map.outputs.insert(label.to_owned(), name.to_owned());
                    }
                    _ => {}
                }
            }
        })
        .register();

    let mic_stream: Rc<RefCell<Option<ActiveStream>>> = Rc::new(RefCell::new(if capture_mic {
        open_mic_stream(
            &core,
            lookup.borrow().resolve_input(input_device.as_deref()),
            shared.input.clone(),
            mic_tx.clone(),
        )
        .inspect_err(|e| eprintln!("voice: mic capture failed: {e}"))
        .ok()
    } else {
        None
    }));

    let playout_stream: Rc<RefCell<Option<ActiveStream>>> = Rc::new(RefCell::new(
        open_playout_stream(
            &core,
            lookup.borrow().resolve_output(output_device.as_deref()),
            shared.mixer.clone(),
        )
        .inspect_err(|e| eprintln!("voice: audio playout failed: {e}"))
        .ok(),
    ));

    let _ = ready_tx.send(Ok(()));

    let _control = control_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        let core = core.clone();
        let lookup = lookup.clone();

        let mic_tx = mic_tx.clone();
        let mic_stream = mic_stream.clone();
        let playout_stream = playout_stream.clone();
        move |msg| match msg {
            Control::SetInputDevice(dev) if capture_mic => {
                let target = lookup.borrow().resolve_input(dev.as_deref());
                *mic_stream.borrow_mut() = None;
                *mic_stream.borrow_mut() =
                    open_mic_stream(&core, target, shared.input.clone(), mic_tx.clone())
                        .inspect_err(|e| eprintln!("voice: switch input failed: {e}"))
                        .ok();
            }
            Control::SetInputDevice(_) => {}
            Control::SetOutputDevice(dev) => {
                let target = lookup.borrow().resolve_output(dev.as_deref());
                *playout_stream.borrow_mut() = None;
                *playout_stream.borrow_mut() =
                    open_playout_stream(&core, target, shared.mixer.clone())
                        .inspect_err(|e| eprintln!("voice: switch output failed: {e}"))
                        .ok();
            }
            Control::Stop => mainloop.quit(),
        }
    });

    mainloop.run();
}

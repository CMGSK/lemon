use super::{ActiveStream, Endpoints, MicFrame, microphone::open_mic_stream, open_playout_stream};
use crate::audio::error::AudioError;
use crate::audio::node::{AudioNode, Direction};
use crate::lifecycle::Worker;
use pipewire::{self as pw, types::ObjectType};
use std::time::Duration;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tokio::sync::{mpsc, watch};
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceStatus {
    pub input: Option<bool>,
    pub output: bool,
}
impl DeviceStatus {
    pub fn unavailable(capture: bool) -> Self {
        Self {
            input: capture.then_some(false),
            output: false,
        }
    }
}

enum Control {
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    Stop,
}

pub(super) struct DeviceManager {
    worker: Worker,
    status: watch::Receiver<DeviceStatus>,
    shutdown: std::sync::mpsc::Sender<()>,
    control: pw::channel::Sender<Control>,
}
impl DeviceManager {
    pub(super) fn start(
        capture_mic: bool,
        input_device: Option<String>,
        output_device: Option<String>,
        shared: Endpoints,
        mic_tx: mpsc::Sender<MicFrame>,
    ) -> Result<Self, AudioError> {
        let (control, control_rx) = pw::channel::channel();
        let unavailable = DeviceStatus::unavailable(capture_mic);
        let (updates, status) = watch::channel(unavailable);
        let (shutdown, stop) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("lemon-pipewire-audio".into())
            .spawn(move || {
                pw::init();
                let mut receiver = Some(control_rx);
                let selection = Rc::new(RefCell::new((input_device, output_device)));
                loop {
                    let result = run_audio_thread(
                        capture_mic,
                        selection.clone(),
                        shared.clone(),
                        mic_tx.clone(),
                        &mut receiver,
                        updates.clone(),
                    );
                    if let Err(e) = result {
                        eprintln!("voice: PipeWire unavailable: {e}");
                    }
                    shared.input.invalidate();
                    updates.send_replace(unavailable);
                    if !matches!(
                        stop.recv_timeout(RETRY),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            control,
            status,
            shutdown,
            worker: Worker::new(thread),
        })
    }
    pub(super) fn status(&self) -> DeviceStatus {
        let status = *self.status.borrow();
        if self.worker.is_finished() {
            DeviceStatus::unavailable(status.input.is_some())
        } else {
            status
        }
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
        let _ = self.shutdown.send(());
        let _ = self.control.send(Control::Stop);
    }
}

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

type Selection = Rc<RefCell<(Option<String>, Option<String>)>>;

fn run_audio_thread(
    capture_mic: bool,
    selection: Selection,
    shared: Endpoints,
    mic_tx: mpsc::Sender<MicFrame>,
    control_rx: &mut Option<pw::channel::Receiver<Control>>,
    updates: watch::Sender<DeviceStatus>,
) -> Result<(), pw::Error> {
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let _errors = core
        .add_listener_local()
        .error({
            let mainloop = mainloop.clone();
            move |id, _, result, _| {
                if id == 0 && result == -libc::EPIPE {
                    mainloop.quit();
                }
            }
        })
        .register();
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
                let Some(node) = AudioNode::from_props(props) else {
                    return;
                };
                let mut lookup = lookup.borrow_mut();
                let devices = match node.direction {
                    Direction::Input => &mut lookup.inputs,
                    Direction::Output => &mut lookup.outputs,
                };
                devices.insert(node.label.to_owned(), node.name.to_owned());
            }
        })
        .register();

    let mut input: Option<ActiveStream> = None;
    let mut output: Option<ActiveStream> = None;
    let streams = core.clone();
    let refresh = Rc::new(RefCell::new(move |command: Option<Control>| {
        let mut selected = selection.borrow_mut();
        match command {
            Some(Control::SetInputDevice(dev)) => {
                selected.0 = dev;
                input = None;
            }
            Some(Control::SetOutputDevice(dev)) => {
                selected.1 = dev;
                output = None;
            }
            _ => {}
        }
        let lookup = lookup.borrow();
        let source = lookup.resolve_input(selected.0.as_deref());
        let sink = lookup.resolve_output(selected.1.as_deref());
        if capture_mic && !(healthy(&input) && settled(&input, &selected.0, &source)) {
            input.take();
            updates.send_modify(|s| s.input = Some(false));
            shared.input.invalidate();
            input = open_mic_stream(
                &streams,
                source,
                shared.input.clone(),
                mic_tx.clone(),
                updates.clone(),
            )
            .inspect_err(|e| eprintln!("voice: microphone failed: {e}"))
            .ok();
        }
        if !(healthy(&output) && settled(&output, &selected.1, &sink)) {
            output.take();
            updates.send_modify(|s| s.output = false);
            output = open_playout_stream(&streams, sink, shared.mixer.clone(), updates.clone())
                .inspect_err(|e| eprintln!("voice: playback failed: {e}"))
                .ok();
        }
    }));
    let listed = core.sync(0)?;
    let _listed = core
        .add_listener_local()
        .done({
            let refresh = refresh.clone();
            move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == listed {
                    refresh.borrow_mut()(None);
                }
            }
        })
        .register();
    let timer = mainloop.loop_().add_timer({
        let refresh = refresh.clone();
        move |_| refresh.borrow_mut()(None)
    });
    let _ = timer.update_timer(Some(RETRY), Some(RETRY));
    let control = control_rx.take().unwrap().attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |command| match command {
            Control::Stop => mainloop.quit(),
            other => refresh.borrow_mut()(Some(other)),
        }
    });
    mainloop.run();
    *control_rx = Some(control.deattach());
    Ok(())
}

pub(super) fn available(state: pw::stream::StreamState) -> bool {
    matches!(
        state,
        pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming
    )
}

fn healthy(stream: &Option<ActiveStream>) -> bool {
    stream.as_ref().is_some_and(|s| {
        !matches!(
            s._stream.state(),
            pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected
        )
    })
}

// A stream opened before its device appeared is playing on the default one.
fn settled(
    stream: &Option<ActiveStream>,
    selected: &Option<String>,
    target: &Option<String>,
) -> bool {
    stream
        .as_ref()
        .is_some_and(|s| s.target == *target || s.target != *selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "starts a private PipeWire server with no physical devices"]
    fn devices_recover_after_pipewire_restart() {
        use std::{
            process::{Child, Command},
            time::Instant,
        };
        const CHILD: &str = "LEMON_PRIVATE_PIPEWIRE_TEST";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let (_, module) = module_path!().split_once("::").unwrap();
            let test = format!("{module}::devices_recover_after_pipewire_restart");
            let run = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", &test])
                .env(CHILD, "1")
                .env("XDG_RUNTIME_DIR", dir.path())
                .env("PIPEWIRE_RUNTIME_DIR", dir.path())
                .env("PIPEWIRE_REMOTE", "pipewire-0")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success(), "{said}");
            assert!(said.contains("1 passed"), "{said}");
            return;
        }
        struct Server(Child);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let start = || Server(Command::new("pipewire").spawn().unwrap());
        let server = start();
        let (engine, _mic) = crate::audio::io::AudioEngine::start(
            true,
            None,
            None,
            100,
            crate::lifecycle::MicrophoneGate::new(true),
            Default::default(),
            Default::default(),
        )
        .unwrap();
        let wait = |ready| {
            let until = Instant::now() + Duration::from_secs(9);
            let expected = DeviceStatus {
                input: Some(ready),
                output: ready,
            };
            while engine.status() != expected {
                assert!(
                    Instant::now() < until,
                    "expected {expected:?}, got {:?}",
                    engine.status()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait(true);
        drop(server);
        wait(false);
        let _replacement = start();
        wait(true);
    }
}

//! How loud others hear our microphone.
//!
//! PipeWire scales lemon's recording before WebRTC gets it, and leaves the
//! device's own volume, which other apps record at, as it is. WebRTC starts a
//! new recording whenever it changes device, so each one is found and scaled
//! as it appears.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::rc::Rc;

use pipewire as pw;
use pw::registry::{GlobalObject, RegistryRc};
use pw::spa;
use pw::types::ObjectType;
use spa::param::ParamType;
use spa::pod::{Object, Pod, Property, PropertyFlags, Value, serialize::PodSerializer};
use spa::utils::dict::DictRef;

use super::{desktop_audio, webrtc_pipewire};

const RECORDING: &str = "Stream/Input/Audio";

/// Dropping it leaves the recording as loud as it is.
pub struct InputVolume {
    requests: pw::channel::Sender<Request>,
}

enum Request {
    Set(f32),
    Stop,
}

impl InputVolume {
    /// Without a PipeWire server the recording stays as it is.
    pub fn start(percent: u8) -> Self {
        let (requests, received) = pw::channel::channel();
        std::thread::spawn(move || {
            if let Err(error) = run(scale(percent), received) {
                eprintln!("voice: couldn't set the input volume: {error}");
            }
        });
        Self { requests }
    }

    pub fn set(&self, percent: u8) {
        self.requests.send(Request::Set(scale(percent))).ok();
    }
}

impl Drop for InputVolume {
    fn drop(&mut self) {
        self.requests.send(Request::Stop).ok();
    }
}

fn scale(percent: u8) -> f32 {
    f32::from(percent) / 100.0
}

/// Runs PipeWire on this thread until asked to stop.
fn run(volume: f32, requests: pw::channel::Receiver<Request>) -> Result<(), Box<dyn Error>> {
    webrtc_pipewire::load()?;
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let recordings = Rc::new(Recordings {
        volume: Cell::new(volume),
        nodes: RefCell::default(),
        ours: RefCell::default(),
    });
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (recordings, registry) = (recordings.clone(), registry.downgrade());
            move |global| {
                if global.type_ == ObjectType::Node
                    && get(global.props, "media.class") == Some(RECORDING)
                    && let Some(registry) = registry.upgrade()
                {
                    recordings.watch(&registry, global);
                }
            }
        })
        .global_remove({
            let recordings = recordings.clone();
            move |id| recordings.forget(id)
        })
        .register();
    let _requests = requests.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |request| match request {
            Request::Set(volume) => recordings.set(volume),
            Request::Stop => mainloop.quit(),
        }
    });
    mainloop.run();
    Ok(())
}

struct Recordings {
    /// 1 records at the device's own volume.
    volume: Cell<f32>,
    /// Every app's, as only a node itself tells whose it is.
    nodes: RefCell<HashMap<u32, (pw::node::NodeListener, pw::node::Node)>>,
    ours: RefCell<HashSet<u32>>,
}

impl Recordings {
    fn watch(self: &Rc<Self>, registry: &RegistryRc, global: &GlobalObject<&DictRef>) {
        let node: pw::node::Node = match registry.bind(global) {
            Ok(node) => node,
            Err(error) => {
                eprintln!("voice: could not inspect a recording: {error}");
                return;
            }
        };
        let id = global.id;
        let listener = node
            .add_listener_local()
            .info({
                let recordings = Rc::downgrade(self);
                move |info| {
                    if is_ours(info.props())
                        && let Some(recordings) = recordings.upgrade()
                    {
                        recordings.adopt(id);
                    }
                }
            })
            .param({
                let recordings = Rc::downgrade(self);
                move |_, _, _, _, props| {
                    if let Some(volume) = props.and_then(read_volume)
                        && let Some(recordings) = recordings.upgrade()
                        && recordings.volume.get() != volume
                    {
                        recordings.apply(id);
                    }
                }
            })
            .register();
        self.nodes.borrow_mut().insert(id, (listener, node));
    }

    /// Reports the recording's volume to `param`, now and as it changes. The
    /// session manager restores the last call's onto every new recording,
    /// sometimes after ours is set.
    fn adopt(&self, id: u32) {
        if self.ours.borrow_mut().insert(id)
            && let Some((_, node)) = self.nodes.borrow().get(&id)
        {
            node.subscribe_params(&[ParamType::Props]);
        }
    }

    fn forget(&self, id: u32) {
        self.ours.borrow_mut().remove(&id);
        self.nodes.borrow_mut().remove(&id);
    }

    fn set(&self, volume: f32) {
        self.volume.set(volume);
        for &id in self.ours.borrow().iter() {
            self.apply(id);
        }
    }

    fn apply(&self, id: u32) {
        let props = volume_props(self.volume.get());
        if let Some((_, node)) = self.nodes.borrow().get(&id)
            && let Some(props) = Pod::from_bytes(&props)
        {
            node.set_param(ParamType::Props, 0, props);
        }
    }
}

/// Whether lemon records it from the microphone, not from other apps to share.
fn is_ours(node: Option<&DictRef>) -> bool {
    get(node, "application.process.id") == Some(&std::process::id().to_string())
        && get(node, "node.name") != Some(&desktop_audio::capture_name())
}

fn get<'a>(props: Option<&'a DictRef>, key: &str) -> Option<&'a str> {
    props?.get(key)
}

/// Sets the volume lemon has to itself: mixers change the one per channel.
fn volume_props(volume: f32) -> Vec<u8> {
    let props = Value::Object(Object {
        type_: spa::utils::SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property {
            key: spa::sys::SPA_PROP_volume,
            flags: PropertyFlags::empty(),
            value: Value::Float(volume),
        }],
    });
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &props)
        .map(|(bytes, _)| bytes.into_inner())
        .expect("writing to memory can't fail")
}

fn read_volume(props: &Pod) -> Option<f32> {
    let volume = spa::utils::Id(spa::sys::SPA_PROP_volume);
    props
        .as_object()
        .ok()?
        .find_prop(volume)?
        .value()
        .get_float()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_ours(pid: u32, name: &str) -> bool {
        let pid = pid.to_string();
        let props = pw::properties::properties! {
            "application.process.id" => pid.as_str(),
            "node.name" => name,
        };
        super::is_ours(Some(props.dict()))
    }

    #[test]
    fn only_our_microphone_is_scaled() {
        let me = std::process::id();
        assert!(is_ours(me, "microphone"));
        assert!(!is_ours(me, &desktop_audio::capture_name()));
        assert!(!is_ours(me + 1, "microphone"));
        assert!(!super::is_ours(None));
    }

    #[test]
    fn reads_the_volume_it_sets() {
        let props = volume_props(0.25);
        assert_eq!(read_volume(Pod::from_bytes(&props).unwrap()), Some(0.25));
    }
}

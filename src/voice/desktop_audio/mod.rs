//! No audio device is created: browsers pause media they can see a device
//! losing, so apps keep playing to the speakers and are linked straight into
//! the capture instead.

mod routing;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use futures::channel::oneshot;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::AudioSourceOptions;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use pipewire as pw;
use pw::properties::properties;
use pw::proxy::ProxyT;
use pw::spa;
use pw::types::ObjectType;
use tokio::sync::mpsc;

use self::routing::{Graph, Link, Props};
use super::webrtc_pipewire;
use crate::runtime::RUNTIME;

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const QUEUE_MS: u32 = 100;
/// WebRTC applies the latest track's to the microphone, and to nothing in a
/// native source, so these keep the microphone's as they are.
const MICROPHONE_OPTIONS: AudioSourceOptions = AudioSourceOptions {
    echo_cancellation: true,
    noise_suppression: true,
    auto_gain_control: true,
};
/// PipeWire chunks waiting for LiveKit. More than this means LiveKit fell
/// behind, and the newest audio is dropped rather than delayed.
const QUEUED_CHUNKS: usize = 16;

/// Dropping it removes the capture stream and its links.
pub struct DesktopAudio {
    source: NativeAudioSource,
    stop: pw::channel::Sender<()>,
}

impl DesktopAudio {
    /// Fails without a PipeWire server.
    pub async fn start() -> Result<Self, String> {
        let source = NativeAudioSource::new(MICROPHONE_OPTIONS, SAMPLE_RATE, CHANNELS, QUEUE_MS);
        let (samples, received) = mpsc::channel(QUEUED_CHUNKS);
        let (stop, stopped) = pw::channel::channel();
        let (ready, started) = oneshot::channel();
        std::thread::Builder::new()
            .name("desktop-audio".into())
            .spawn(move || run(samples, stopped, ready))
            .map_err(|error| error.to_string())?;
        started
            .await
            .map_err(|_| "the PipeWire thread died".to_owned())??;
        RUNTIME.spawn(forward(source.clone(), received));
        Ok(Self { source, stop })
    }

    pub fn source(&self) -> NativeAudioSource {
        self.source.clone()
    }
}

impl Drop for DesktopAudio {
    fn drop(&mut self) {
        self.stop.send(()).ok();
    }
}

async fn forward(source: NativeAudioSource, mut samples: mpsc::Receiver<Vec<i16>>) {
    while let Some(samples) = samples.recv().await {
        let frame = AudioFrame {
            samples_per_channel: samples.len() as u32 / CHANNELS,
            data: samples.into(),
            sample_rate: SAMPLE_RATE,
            num_channels: CHANNELS,
        };
        if let Err(error) = source.capture_frame(&frame).await {
            eprintln!("voice: desktop audio dropped: {error}");
            return;
        }
    }
}

/// Runs PipeWire on this thread until `stop` fires.
fn run(
    samples: mpsc::Sender<Vec<i16>>,
    stop: pw::channel::Receiver<()>,
    ready: oneshot::Sender<Result<(), String>>,
) {
    if let Err(error) = webrtc_pipewire::load() {
        ready.send(Err(error.to_owned())).ok();
        return;
    }
    pw::init();
    let pipewire = match Capture::open(samples) {
        Ok(pipewire) => pipewire,
        Err(error) => {
            ready.send(Err(error.to_string())).ok();
            return;
        }
    };
    ready.send(Ok(())).ok();
    let mainloop = pipewire.mainloop.clone();
    let _stop = stop.attach(pipewire.mainloop.loop_(), move |()| mainloop.quit());
    pipewire.mainloop.run();
}

pub(super) fn capture_name() -> String {
    format!("lemon-screen-audio-{}", std::process::id())
}

/// Everything PipeWire needs kept alive while capturing. Fields drop in
/// order, and a listener must go before the object it listens to.
struct Capture {
    _graph_listener: pw::registry::Listener,
    _router: Rc<RefCell<Router>>,
    _stream_listener: pw::stream::StreamListener<()>,
    _stream: pw::stream::StreamRc,
    _registry: pw::registry::RegistryRc,
    _core: pw::core::CoreRc,
    _context: pw::context::ContextRc,
    mainloop: pw::main_loop::MainLoopRc,
}

impl Capture {
    fn open(samples: mpsc::Sender<Vec<i16>>) -> Result<Self, pw::Error> {
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        let registry = core.get_registry_rc()?;
        let router = Rc::new(RefCell::new(Router {
            core: core.clone(),
            graph: Graph::default(),
            links: HashMap::new(),
            broken: Rc::default(),
            nodes: HashMap::new(),
        }));
        let graph_listener = registry
            .add_listener_local()
            .global({
                let (router, registry) = (router.clone(), registry.downgrade());
                move |global| match global.type_ {
                    ObjectType::Node => {
                        if let Some(registry) = registry.upgrade() {
                            watch_node(&router, &registry, global);
                        }
                    }
                    ObjectType::Port => {
                        let mut router = router.borrow_mut();
                        router.graph.add_port(global.id, &to_props(global.props));
                        router.grew();
                    }
                    _ => {}
                }
            })
            .global_remove({
                let router = router.clone();
                move |id| {
                    let mut router = router.borrow_mut();
                    router.nodes.remove(&id);
                    router.graph.remove(id);
                    router.relink();
                }
            })
            .register();

        let stream = pw::stream::StreamRc::new(
            core.clone(),
            "lemon-screen-audio-capture",
            properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
                "node.name" => capture_name().as_str(),
                // The session manager must leave it alone: linking it to
                // anything else, such as the speakers' monitor, would echo
                // the call back to its viewers.
                "node.autoconnect" => "false",
                "node.dont-reconnect" => "true",
            },
        )?;
        let stream_listener = stream
            .add_local_listener::<()>()
            .process(move |stream, _| {
                if let Some(chunk) = read_samples(stream) {
                    samples.try_send(chunk).ok();
                }
            })
            .register()?;
        let format = audio_format()?;
        let mut params = [spa::pod::Pod::from_bytes(&format).ok_or(pw::Error::CreationFailed)?];
        stream.connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )?;

        Ok(Self {
            _graph_listener: graph_listener,
            _router: router,
            _stream_listener: stream_listener,
            _stream: stream,
            _registry: registry,
            _core: core,
            _context: context,
            mainloop,
        })
    }
}

/// Keeps the links matching the graph as PipeWire announces it.
struct Router {
    core: pw::core::CoreRc,
    graph: Graph,
    links: HashMap<Link, (pw::proxy::ProxyListener, pw::link::Link)>,
    /// Links PipeWire refused or removed. They wait for the graph to grow
    /// before another try, as retrying straight away could repeat forever.
    broken: Rc<RefCell<HashSet<Link>>>,
    nodes: HashMap<u32, (pw::node::NodeListener, pw::node::Node)>,
}

impl Router {
    fn grew(&mut self) {
        let broken = std::mem::take(&mut *self.broken.borrow_mut());
        // Their proxies go too, or the retry would take them for working links.
        self.links.retain(|link, _| !broken.contains(link));
        self.relink();
    }

    /// A dropped link proxy removes its link, since none of them linger.
    fn relink(&mut self) {
        let wanted = self.graph.links(&capture_name(), std::process::id());
        let broken = self.broken.borrow();
        self.links
            .retain(|link, _| wanted.contains(link) && !broken.contains(link));
        for link in wanted {
            if self.links.contains_key(&link) || broken.contains(&link) {
                continue;
            }
            let created = self.core.create_object::<pw::link::Link>(
                "link-factory",
                &properties! {
                    "object.linger" => "false",
                    "link.passive" => "true",
                    *pw::keys::LINK_OUTPUT_NODE => link.output_node.to_string(),
                    *pw::keys::LINK_OUTPUT_PORT => link.output_port.to_string(),
                    *pw::keys::LINK_INPUT_NODE => link.input_node.to_string(),
                    *pw::keys::LINK_INPUT_PORT => link.input_port.to_string(),
                },
            );
            match created {
                Ok(proxy) => {
                    let listener = watch_link(&self.broken, link, &proxy);
                    self.links.insert(link, (listener, proxy));
                }
                Err(error) => eprintln!("voice: could not route app audio: {error}"),
            }
        }
    }
}

fn watch_link(
    broken: &Rc<RefCell<HashSet<Link>>>,
    link: Link,
    proxy: &pw::link::Link,
) -> pw::proxy::ProxyListener {
    let (on_removed, on_error) = (broken.clone(), broken.clone());
    proxy
        .upcast_ref()
        .add_listener_local()
        .removed(move || {
            on_removed.borrow_mut().insert(link);
        })
        .error(move |_, _, message| {
            eprintln!("voice: PipeWire refused to route app audio: {message}");
            on_error.borrow_mut().insert(link);
        })
        .register()
}

/// Adds the node to the graph once its own properties arrive. The registry
/// leaves out the process id, and an app playing through pipewire-pulse
/// shares its client with every other, so only the node tells lemon's own
/// playback apart.
fn watch_node(
    router: &Rc<RefCell<Router>>,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>,
) {
    let node: pw::node::Node = match registry.bind(global) {
        Ok(node) => node,
        Err(error) => {
            eprintln!("voice: could not inspect an audio node: {error}");
            return;
        }
    };
    let id = global.id;
    let listener = node
        .add_listener_local()
        .info({
            let router = Rc::downgrade(router);
            move |info| {
                // Other updates carry no properties.
                if !info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
                    return;
                }
                let Some(router) = router.upgrade() else {
                    return;
                };
                let mut router = router.borrow_mut();
                router.graph.add_node(id, to_props(info.props()));
                router.grew();
            }
        })
        .register();
    router.borrow_mut().nodes.insert(id, (listener, node));
}

fn to_props(dict: Option<&spa::utils::dict::DictRef>) -> Props {
    dict.map(|dict| {
        dict.iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    })
    .unwrap_or_default()
}

/// Interleaved stereo at 48 kHz, which PipeWire converts to.
fn audio_format() -> Result<Vec<u8>, pw::Error> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(CHANNELS);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let format = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    });
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &format)
        .map(|(bytes, _)| bytes.into_inner())
        .map_err(|_| pw::Error::CreationFailed)
}

fn read_samples(stream: &pw::stream::Stream) -> Option<Vec<i16>> {
    let mut buffer = stream.dequeue_buffer()?;
    let data = buffer.datas_mut().first_mut()?;
    let chunk = data.chunk();
    let start = chunk.offset() as usize;
    let end = start + chunk.size() as usize;
    let bytes = data.data()?.get(start..end)?;
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&sample| {
                let sample = f32::from_le_bytes(sample);
                (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
            })
            .collect(),
    )
}

#[cfg(test)]
pub(crate) mod routing;
#[cfg(not(test))]
mod routing;
mod sound;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use futures::channel::oneshot;
use pipewire as pw;
use pw::properties::properties;
use pw::proxy::ProxyT;
use pw::spa;
use pw::types::ObjectType;
use tokio::sync::mpsc;

use self::routing::{Graph, Link, PLAYBACK_STREAM};
pub(crate) use self::sound::SharedSound;
use super::error::AudioError;

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const QUEUED_CHUNKS: usize = 16;

pub(crate) struct Chunk {
    pub captured: std::time::Instant,
    pub samples: Vec<f32>,
}

pub struct DesktopAudio {
    _worker: crate::lifecycle::Worker,
    stop: pw::channel::Sender<()>,
}

impl DesktopAudio {
    pub async fn start(sound: SharedSound) -> Result<(Self, mpsc::Receiver<Chunk>), AudioError> {
        let (samples, received) = mpsc::channel(QUEUED_CHUNKS);
        let (stop, stopped) = pw::channel::channel();
        let (ready, started) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("desktop-audio".into())
            .spawn(move || run(sound, samples, stopped, ready))?;
        let capture = Self {
            stop,
            _worker: crate::lifecycle::Worker::new(thread),
        };
        started.await.map_err(|_| AudioError::ThreadDied)??;
        Ok((capture, received))
    }
}

impl Drop for DesktopAudio {
    fn drop(&mut self) {
        self.stop.send(()).ok();
    }
}

fn run(
    sound: SharedSound,
    samples: mpsc::Sender<Chunk>,
    stop: pw::channel::Receiver<()>,
    ready: oneshot::Sender<Result<(), pw::Error>>,
) {
    pw::init();
    let pipewire = match Capture::open(sound, samples) {
        Ok(pipewire) => pipewire,
        Err(error) => {
            ready.send(Err(error)).ok();
            return;
        }
    };
    ready.send(Ok(())).ok();
    let mainloop = pipewire.mainloop.clone();
    let _stop = stop.attach(pipewire.mainloop.loop_(), move |()| mainloop.quit());
    pipewire.mainloop.run();
}

pub(crate) fn capture_name() -> String {
    format!("lemon-screen-audio-{}", std::process::id())
}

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
    fn open(sound: SharedSound, samples: mpsc::Sender<Chunk>) -> Result<Self, pw::Error> {
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        let registry = core.get_registry_rc()?;
        let router = Rc::new(RefCell::new(Router {
            core: core.clone(),
            graph: Graph::new(sound),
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
                        if is_relevant_node(global.props)
                            && let Some(registry) = registry.upgrade()
                        {
                            watch_node(&router, &registry, global);
                        }
                    }
                    ObjectType::Client => {
                        if let Some(dict) = global.props {
                            router
                                .borrow_mut()
                                .graph
                                .add_client(global.id, dict.get("pipewire.sec.pid"));
                        }
                    }
                    ObjectType::Port => {
                        let mut router = router.borrow_mut();
                        if let Some(dict) = global.props {
                            router.graph.add_port_fields(
                                global.id,
                                dict.get("node.id"),
                                dict.get("port.monitor"),
                                dict.get("port.direction"),
                                dict.get("audio.channel"),
                            );
                        }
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
                "node.autoconnect" => "false",
                "node.dont-reconnect" => "true",
            },
        )?;
        let stream_listener = stream
            .add_local_listener::<()>()
            .state_changed({
                let mainloop = mainloop.clone();
                move |_, _, _, state| {
                    if matches!(
                        state,
                        pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected
                    ) {
                        mainloop.quit();
                    }
                }
            })
            .process(move |stream, _| {
                if let Some(chunk) = read_samples(stream) {
                    samples
                        .try_send(Chunk {
                            captured: std::time::Instant::now(),
                            samples: chunk,
                        })
                        .ok();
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

struct Router {
    core: pw::core::CoreRc,
    graph: Graph,
    links: HashMap<Link, (pw::proxy::ProxyListener, pw::link::Link)>,
    broken: Rc<RefCell<HashSet<Link>>>,
    nodes: HashMap<u32, (pw::node::NodeListener, pw::node::Node)>,
}

impl Router {
    fn grew(&mut self) {
        let broken = std::mem::take(&mut *self.broken.borrow_mut());
        self.links.retain(|link, _| !broken.contains(link));
        self.relink();
    }

    fn relink(&mut self) {
        let wanted = self.graph.links(&capture_name());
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
                if !info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
                    return;
                }
                let Some(router) = router.upgrade() else {
                    return;
                };
                let mut router = router.borrow_mut();
                if let Some(dict) = info.props() {
                    router.graph.add_node_fields(
                        id,
                        dict.get("node.name"),
                        dict.get("media.class"),
                        dict.get("application.process.id"),
                        dict.get("client.id"),
                    );
                }
                router.grew();
            }
        })
        .register();
    router.borrow_mut().nodes.insert(id, (listener, node));
}

fn is_relevant_node(dict: Option<&spa::utils::dict::DictRef>) -> bool {
    let Some(dict) = dict else {
        return true;
    };
    let class = dict.get("media.class");
    let name = dict.get("node.name");
    class.is_none()
        || class == Some(PLAYBACK_STREAM)
        || name.is_some_and(|n| n.starts_with("lemon-screen-audio-"))
}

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

fn read_samples(stream: &pw::stream::Stream) -> Option<Vec<f32>> {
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
            .map(|&sample| f32::from_le_bytes(sample).clamp(-1.0, 1.0))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use super::*;
    use crate::audio::io::AudioEngine;
    use lemon_video::WindowApp;

    fn captured_sources() -> Vec<String> {
        let output = Command::new("pw-link")
            .arg("-l")
            .output()
            .expect("pw-link runs");
        let listing = String::from_utf8_lossy(&output.stdout);
        let capture = capture_name();
        let mut sources = Vec::new();
        let mut output_port = "";
        for line in listing.lines() {
            match line.trim_start().strip_prefix("|-> ") {
                Some(input) if input.starts_with(&capture) => sources.push(output_port.to_owned()),
                Some(_) => {}
                None if !line.starts_with(' ') => output_port = line,
                None => {}
            }
        }
        sources
    }

    struct Player(Child);

    impl Drop for Player {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    fn play(name: &str) -> Player {
        let properties = format!(r#"{{ "node.name": "{name}" }}"#);
        let child = Command::new("pw-cat")
            .args(["--playback", "--raw", "--format", "s16"])
            .args(["--rate", "48000", "--channels", "2"])
            .args(["--properties", &properties, "-"])
            .stdin(Stdio::from(
                std::fs::File::open("/dev/zero").expect("opens"),
            ))
            .stdout(Stdio::null())
            .spawn()
            .expect("pw-cat runs");
        Player(child)
    }

    #[test]
    #[ignore = "needs PipeWire"]
    fn the_share_carries_other_apps_but_not_the_call() {
        let (_engine, _mic) = AudioEngine::start(
            false,
            None,
            None,
            100,
            crate::lifecycle::MicrophoneGate::new(true),
            Default::default(),
            Default::default(),
        )
        .expect("plays the call");
        let other_app = play("lemon-test-other-app");
        let _third_app = play("lemon-test-third-app");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let sources_of = |sound| {
            let (_capture, _samples) = runtime
                .block_on(DesktopAudio::start(sound))
                .expect("captures");
            std::thread::sleep(Duration::from_secs(2));
            captured_sources()
        };

        let sources = sources_of(SharedSound::AllButVoices);
        assert!(
            sources
                .iter()
                .any(|port| port.starts_with("lemon-test-other-app:")),
            "another app's audio is shared: {sources:?}"
        );
        assert!(
            !sources
                .iter()
                .any(|port| port.starts_with("lemon-voice-playback:")),
            "the call is not shared: {sources:?}"
        );

        let sources = sources_of(SharedSound::App(WindowApp {
            process: other_app.0.id(),
            others: HashSet::new(),
        }));
        assert!(!sources.is_empty(), "the app is shared");
        assert!(
            sources
                .iter()
                .all(|port| port.starts_with("lemon-test-other-app:")),
            "only the app is shared: {sources:?}"
        );
    }
}

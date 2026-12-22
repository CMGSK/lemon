use std::fs::File;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use memmap2::MmapRaw;
use wayland_client::Connection;
use wayland_protocols::ext::foreign_toplevel_list::v1::server::{
    ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_foreign_toplevel_image_capture_source_manager_v1::{
        self, ExtForeignToplevelImageCaptureSourceManagerV1,
    },
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_server::backend::{ClientData, GlobalId};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::protocol::wl_shm::{self, WlShm};
use wayland_server::protocol::wl_shm_pool::{self, WlShmPool};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

const WINDOWS: [(&str, &str, &str); 3] = [
    ("ours", "Lemon", "lemon"),
    ("game", "Playing", "org.example.Game"),
    ("untitled", "", "org.example.Untitled"),
];

pub struct Behaviour {
    pub size: (u32, u32),
    pub failures: u32,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            size: (640, 480),
            failures: 0,
        }
    }
}

pub struct Desktop {
    display: DisplayHandle,
    orders: Arc<Mutex<Vec<Order>>>,
    copies: Arc<AtomicU32>,
    sessions: Arc<AtomicU32>,
    over: Arc<AtomicBool>,
}

enum Order {
    Resize(u32, u32),
    Close,
}

struct State {
    size: (u32, u32),
    failures: u32,
    sessions: Vec<ExtImageCopyCaptureSessionV1>,
    waiting: Option<Copy>,
    changed: bool,
    copies: Arc<AtomicU32>,
    opened: Arc<AtomicU32>,
}

struct Copy {
    frame: ExtImageCopyCaptureFrameV1,
    buffer: WlBuffer,
}

struct Plain;
impl ClientData for Plain {}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
    }
}

impl Desktop {
    pub fn start(behaviour: Behaviour) -> Self {
        let mut display = Display::<State>::new().unwrap();
        let handle = display.handle();
        global::<WlShm>(&handle, 1);
        global::<ExtForeignToplevelListV1>(&handle, 1);
        global::<ExtForeignToplevelImageCaptureSourceManagerV1>(&handle, 1);
        global::<ExtOutputImageCaptureSourceManagerV1>(&handle, 1);
        global::<ExtImageCopyCaptureManagerV1>(&handle, 1);
        handle.create_global::<State, WlOutput, _>(4, ("DP-1", 1920, "Unknown", "Unknown"));
        handle.create_global::<State, WlOutput, _>(4, ("DP-2", 0, "ACME", "Left"));

        let copies = Arc::new(AtomicU32::new(0));
        let sessions = Arc::new(AtomicU32::new(0));
        let over = Arc::new(AtomicBool::new(false));
        let orders = Arc::<Mutex<Vec<Order>>>::default();
        let mut state = State {
            size: behaviour.size,
            failures: behaviour.failures,
            sessions: Vec::new(),
            waiting: None,
            changed: false,
            copies: copies.clone(),
            opened: sessions.clone(),
        };
        let (todo, finished) = (orders.clone(), over.clone());
        std::thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                display.dispatch_clients(&mut state).unwrap();
                if state.waiting.is_some() {
                    for order in todo.lock().unwrap().drain(..) {
                        state.follow(&order);
                    }
                }
                state.copy();
                display.flush_clients().unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Self {
            display: handle,
            orders,
            copies,
            sessions,
            over,
        }
    }

    pub fn connect(&self) -> Connection {
        let (ours, theirs) = UnixStream::pair().unwrap();
        self.display
            .clone()
            .insert_client(theirs, Arc::new(Plain))
            .unwrap();
        Connection::from_socket(ours).unwrap()
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.orders
            .lock()
            .unwrap()
            .push(Order::Resize(width, height));
    }

    pub fn close(&self) {
        self.orders.lock().unwrap().push(Order::Close);
    }

    pub async fn wait_for_sessions(&self, count: u32) {
        while self.sessions.load(Ordering::Relaxed) < count {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    pub fn copies(&self) -> u32 {
        self.copies.load(Ordering::Relaxed)
    }
}

fn global<I: Resource + 'static>(display: &DisplayHandle, version: u32) -> GlobalId
where
    State: GlobalDispatch<I, ()>,
{
    display.create_global::<State, I, ()>(version, ())
}

impl State {
    fn follow(&mut self, order: &Order) {
        let session = self.sessions.last().unwrap();
        match *order {
            Order::Resize(width, height) => {
                self.size = (width, height);
                self.changed = true;
                self.describe(session);
            }
            Order::Close => session.stopped(),
        }
    }

    fn describe(&self, session: &ExtImageCopyCaptureSessionV1) {
        session.buffer_size(self.size.0, self.size.1);
        session.shm_format(wl_shm::Format::Xrgb8888);
        session.done();
    }

    fn copy(&mut self) {
        self.waiting.take_if(|copy| !copy.frame.is_alive());
        if !self.changed {
            return;
        }
        let Some(Copy { frame, buffer }) = self.waiting.take() else {
            return;
        };
        if self.failures > 0 {
            self.failures -= 1;
            frame.failed(FailureReason::Unknown);
            return;
        }
        let target = buffer.data::<Target>().unwrap();
        if target.size != self.size {
            frame.failed(FailureReason::BufferConstraints);
            return;
        }
        for at in 0..target.map.len() {
            // SAFETY: `at` is inside the map, which nothing else writes to.
            unsafe { target.map.as_mut_ptr().add(at).write_volatile(200) };
        }
        self.changed = false;
        self.copies.fetch_add(1, Ordering::Relaxed);
        frame.transform(wl_output::Transform::Normal);
        frame.ready();
    }
}

macro_rules! plain_global {
    ($($interface:ty),*) => {$(
        impl GlobalDispatch<$interface, ()> for State {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$interface>,
                (): &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(new, ());
            }
        }
    )*};
}

plain_global!(
    WlShm,
    ExtForeignToplevelImageCaptureSourceManagerV1,
    ExtOutputImageCaptureSourceManagerV1,
    ExtImageCopyCaptureManagerV1
);

impl GlobalDispatch<WlOutput, (&'static str, i32, &'static str, &'static str)> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlOutput>,
        &(name, x, make, model): &(&'static str, i32, &'static str, &'static str),
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(new, ());
        output.geometry(
            x,
            0,
            0,
            0,
            wl_output::Subpixel::Unknown,
            make.into(),
            model.into(),
            wl_output::Transform::Normal,
        );
        output.name(name.into());
        output.done();
    }
}

impl GlobalDispatch<ExtForeignToplevelListV1, ()> for State {
    fn bind(
        _: &mut Self,
        display: &DisplayHandle,
        client: &Client,
        new: New<ExtForeignToplevelListV1>,
        (): &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let list = init.init(new, ());
        for (id, title, app) in WINDOWS {
            let window = client
                .create_resource::<ExtForeignToplevelHandleV1, (), Self>(display, 1, ())
                .unwrap();
            list.toplevel(&window);
            window.identifier(id.into());
            window.title(title.into());
            window.app_id(app.into());
            window.done();
        }
    }
}

macro_rules! dispatch {
    ($interface:ty, $data:ty, |$state:ident, $resource:ident, $request:ident, $own:ident, $init:ident| $body:block) => {
        impl Dispatch<$interface, $data> for State {
            fn request(
                $state: &mut Self,
                _: &Client,
                $resource: &$interface,
                $request: <$interface as Resource>::Request,
                $own: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) $body
        }
    };
}

struct Target {
    map: MmapRaw,
    size: (u32, u32),
}

dispatch!(WlShm, (), |_state, _shm, request, _own, init| {
    if let wl_shm::Request::CreatePool { id, fd, .. } = request {
        init.init(id, File::from(fd));
    }
});

dispatch!(WlShmPool, File, |_state, _pool, request, memory, init| {
    if let wl_shm_pool::Request::CreateBuffer {
        id, width, height, ..
    } = request
    {
        let target = Target {
            map: MmapRaw::map_raw(memory).unwrap(),
            size: (width as u32, height as u32),
        };
        init.init(id, target);
    }
});

dispatch!(
    ExtForeignToplevelListV1,
    (),
    |_state, list, request, _own, _init| {
        if let ext_foreign_toplevel_list_v1::Request::Stop = request {
            list.finished();
        }
    }
);

dispatch!(
    ExtForeignToplevelImageCaptureSourceManagerV1,
    (),
    |_state, _manager, request, _own, init| {
        use ext_foreign_toplevel_image_capture_source_manager_v1::Request;
        if let Request::CreateSource { source, .. } = request {
            init.init(source, ());
        }
    }
);

dispatch!(
    ExtOutputImageCaptureSourceManagerV1,
    (),
    |_state, _manager, request, _own, init| {
        use ext_output_image_capture_source_manager_v1::Request;
        if let Request::CreateSource { source, .. } = request {
            init.init(source, ());
        }
    }
);

dispatch!(
    ExtImageCopyCaptureManagerV1,
    (),
    |state, _manager, request, _own, init| {
        use ext_image_copy_capture_manager_v1::Request;
        if let Request::CreateSession { session, .. } = request {
            let session = init.init(session, ());
            state.describe(&session);
            state.sessions.retain(Resource::is_alive);
            state.changed |= state.sessions.is_empty();
            state.sessions.push(session);
            state.opened.fetch_add(1, Ordering::Relaxed);
        }
    }
);

dispatch!(
    ExtImageCopyCaptureSessionV1,
    (),
    |_state, _session, request, _own, init| {
        use ext_image_copy_capture_session_v1::Request;
        if let Request::CreateFrame { frame } = request {
            init.init(frame, Mutex::new(None));
        }
    }
);

dispatch!(
    ExtImageCopyCaptureFrameV1,
    Mutex<Option<WlBuffer>>,
    |state, frame, request, attached, _init| {
        use ext_image_copy_capture_frame_v1::Request;
        match request {
            Request::AttachBuffer { buffer } => *attached.lock().unwrap() = Some(buffer),
            Request::Capture => {
                state.waiting = Some(Copy {
                    frame: frame.clone(),
                    buffer: attached.lock().unwrap().take().unwrap(),
                });
            }
            _ => {}
        }
    }
);

dispatch!(WlOutput, (), |_state, _resource, _request, _own, _init| {});
dispatch!(
    ExtForeignToplevelHandleV1,
    (),
    |_state, _resource, _request, _own, _init| {}
);
dispatch!(
    ExtImageCaptureSourceV1,
    (),
    |_state, _resource, _request, _own, _init| {}
);
dispatch!(WlBuffer, Target, |_state,
                             _buffer,
                             _request,
                             _own,
                             _init| {});

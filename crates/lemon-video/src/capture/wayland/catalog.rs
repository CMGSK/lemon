use anyhow::Context as _;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;

// The version that brings an output's name and description.
const NAMED_OUTPUT: u32 = 4;

pub struct Catalog {
    pub globals: GlobalList,
    queue: EventQueue<Entries>,
    entries: Entries,
}

#[derive(Default)]
struct Entries {
    windows: Vec<Window>,
    screens: Vec<Screen>,
}

pub struct Window {
    pub handle: ExtForeignToplevelHandleV1,
    pub id: String,
    pub title: String,
    pub app_id: String,
    closed: bool,
}

pub struct Screen {
    pub output: WlOutput,
    pub name: String,
    model: String,
    description: String,
    position: (i32, i32),
}

impl Screen {
    pub fn label(&self) -> &str {
        first_known([&self.model, &self.description, &self.name])
    }
}

impl Window {
    pub fn label(&self) -> &str {
        first_known([&self.title, &self.app_id])
    }
}

fn first_known<const N: usize>(names: [&str; N]) -> &str {
    names
        .into_iter()
        .find(|name| !name.trim().is_empty())
        .unwrap_or_default()
}

impl Catalog {
    pub fn open(connection: &Connection) -> anyhow::Result<Self> {
        let (globals, queue) = registry_queue_init(connection)?;
        Ok(Self {
            globals,
            queue,
            entries: Entries::default(),
        })
    }

    pub fn can_capture(&self) -> bool {
        [
            ExtForeignToplevelListV1::interface(),
            ExtForeignToplevelImageCaptureSourceManagerV1::interface(),
            ExtOutputImageCaptureSourceManagerV1::interface(),
            ExtImageCopyCaptureManagerV1::interface(),
        ]
        .into_iter()
        .all(|wanted| {
            self.globals
                .contents()
                .with_list(|globals| globals.iter().any(|global| global.interface == wanted.name))
        })
    }

    pub fn read(&mut self) -> anyhow::Result<()> {
        let handle = self.queue.handle();
        let list: ExtForeignToplevelListV1 = self
            .globals
            .bind(&handle, 1..=1, ())
            .context("the desktop doesn't list its windows")?;
        let outputs = self.globals.contents().with_list(|globals| {
            globals
                .iter()
                .filter(|global| global.interface == WlOutput::interface().name)
                .filter(|global| global.version >= NAMED_OUTPUT)
                .map(|global| global.name)
                .collect::<Vec<_>>()
        });
        for name in outputs {
            let output = self
                .globals
                .registry()
                .bind(name, NAMED_OUTPUT, &handle, ());
            self.entries.screens.push(Screen {
                output,
                name: String::new(),
                model: String::new(),
                description: String::new(),
                position: (0, 0),
            });
        }
        self.queue.roundtrip(&mut self.entries)?;
        list.stop();
        self.queue.roundtrip(&mut self.entries)?;
        Ok(())
    }

    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.entries.windows.iter().filter(|window| !window.closed)
    }

    pub fn screens(&self) -> Vec<&Screen> {
        let mut screens: Vec<_> = self.entries.screens.iter().collect();
        screens.sort_by(|a, b| (a.position, &a.name).cmp(&(b.position, &b.name)));
        screens
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Entries {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for Entries {
    fn event(
        entries: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(screen) = entries
            .screens
            .iter_mut()
            .find(|screen| screen.output == *output)
        else {
            return;
        };
        match event {
            wl_output::Event::Geometry {
                x, y, make, model, ..
            } => {
                screen.position = (x, y);
                screen.model = [make, model]
                    .into_iter()
                    .filter(|part| part != "Unknown")
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            wl_output::Event::Name { name } => screen.name = name,
            wl_output::Event::Description { description } => screen.description = description,
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for Entries {
    fn event(
        entries: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            entries.windows.push(Window {
                handle: toplevel,
                id: String::new(),
                title: String::new(),
                app_id: String::new(),
                closed: false,
            });
        }
    }

    event_created_child!(Entries, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for Entries {
    fn event(
        entries: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(window) = entries
            .windows
            .iter_mut()
            .find(|window| window.handle == *handle)
        else {
            return;
        };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                window.id = identifier;
            }
            ext_foreign_toplevel_handle_v1::Event::Title { title } => window.title = title,
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => window.app_id = app_id,
            ext_foreign_toplevel_handle_v1::Event::Closed => window.closed = true,
            _ => {}
        }
    }
}

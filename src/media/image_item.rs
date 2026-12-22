use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    App, Asset as _, EntityId, ImageCacheError, ImageCacheItem, RenderImage, Resource, SharedUri,
    Task, Window,
};

use lemon_components::picture::{SizedImage, wanted_pixels};

type Loaded = Result<Arc<RenderImage>, ImageCacheError>;

pub(super) enum Item {
    Whole(ImageCacheItem),
    Sized(SizedItem),
}

pub(super) struct SizedItem {
    progress: Rc<RefCell<Progress>>,
    _task: Task<()>,
}

enum Progress {
    Loading(HashSet<EntityId>),
    Loaded(Loaded),
}

impl Item {
    pub fn new(resource: &Resource, cx: &mut App) -> Self {
        match resource {
            Resource::Uri(url) if wanted_pixels(url).is_some() => {
                Self::Sized(SizedItem::new(url.clone(), cx))
            }
            _ => Self::Whole(ImageCacheItem::new(resource, cx)),
        }
    }

    pub fn get(&self) -> Option<Loaded> {
        match self {
            Self::Whole(item) => item.get(),
            Self::Sized(item) => match &*item.progress.borrow() {
                Progress::Loading(_) => None,
                Progress::Loaded(image) => Some(image.clone()),
            },
        }
    }

    pub fn use_image(&self, window: &Window) -> Option<Loaded> {
        match self {
            Self::Whole(item) => item.use_image(window),
            Self::Sized(item) => {
                if let Progress::Loading(views) = &mut *item.progress.borrow_mut() {
                    views.insert(window.current_view());
                }
                self.get()
            }
        }
    }
}

impl SizedItem {
    fn new(url: SharedUri, cx: &mut App) -> Self {
        let progress = Rc::new(RefCell::new(Progress::Loading(HashSet::new())));
        let load = SizedImage::load(url, cx);
        let load = cx.background_executor().spawn(load);
        let done = Rc::downgrade(&progress);
        let task = cx.spawn(async move |cx| {
            let image = load.await;
            let Some(progress) = done.upgrade() else {
                return;
            };
            let before = progress.replace(Progress::Loaded(image));
            if let Progress::Loading(views) = before {
                cx.update(|cx| views.into_iter().for_each(|view| cx.notify(view)));
            }
        });
        Self {
            progress,
            _task: task,
        }
    }
}

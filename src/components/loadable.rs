use gpui_kit::SharedString;

use crate::api;

/// Data a view fetched once and shows when it arrives.
pub enum Loadable<T> {
    Loading,
    Loaded(T),
    Failed(SharedString),
}

impl<T> From<api::Result<T>> for Loadable<T> {
    fn from(result: api::Result<T>) -> Self {
        match result {
            Ok(value) => Self::Loaded(value),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

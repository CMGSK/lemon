use gpui_kit::SharedString;

use fluxer_client as api;

pub enum Loadable<T> {
    Loading,
    Loaded(T),
    Failed(SharedString),
}

impl<T> From<Result<T, SharedString>> for Loadable<T> {
    fn from(result: Result<T, SharedString>) -> Self {
        match result {
            Ok(value) => Self::Loaded(value),
            Err(error) => Self::Failed(error),
        }
    }
}

impl<T> From<api::Result<T>> for Loadable<T> {
    fn from(result: api::Result<T>) -> Self {
        match result {
            Ok(value) => Self::Loaded(value),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

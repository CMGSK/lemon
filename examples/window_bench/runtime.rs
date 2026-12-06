//! The tokio runtime the app's voice code runs on.

use std::sync::LazyLock;

pub static RUNTIME: LazyLock<tokio::runtime::Runtime> =
    LazyLock::new(|| tokio::runtime::Runtime::new().expect("start the tokio runtime"));

//! What lemon keeps on disk between launches: the account and settings in
//! SQLite, and downloaded media in a size-bounded file cache.

pub mod disk_cache;
mod store;

pub use disk_cache::DiskCache;
pub use store::{Result, SavedSession, Store, StoreError};

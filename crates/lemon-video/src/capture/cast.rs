use std::any::Any;
use std::os::fd::OwnedFd;

pub struct Cast {
    pub remote: Option<OwnedFd>,
    pub node: u32,
    pub session: Box<dyn Any + Send>,
}

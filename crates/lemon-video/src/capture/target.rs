#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum CaptureTarget {
    #[default]
    Ask,
    Window(String),
    Screen(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureSource {
    pub target: CaptureTarget,
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct CaptureSources {
    pub windows: Vec<CaptureSource>,
    pub screens: Vec<CaptureSource>,
}

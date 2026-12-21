//! What an instance says about itself before anyone signs in.

mod identity;

use serde::Deserialize;

pub use identity::{Branding, Identity};

#[derive(Debug, Deserialize)]
pub struct WellKnown {
    pub api_code_version: u32,
    pub endpoints: Endpoints,
    #[serde(default)]
    pub features: InstanceFeatures,
    #[serde(default, deserialize_with = "crate::limits::lenient")]
    pub limits: Option<crate::limits::LimitConfig>,
    #[serde(default)]
    pub app_public: AppPublic,
}

/// What the server shows anyone, signed in or not.
#[derive(Debug, Default, Deserialize)]
pub struct AppPublic {
    #[serde(default)]
    pub branding: Branding,
}

#[derive(Debug, Default, Deserialize)]
pub struct InstanceFeatures {
    #[serde(default)]
    pub self_hosted: bool,
}

#[derive(Debug, Deserialize)]
pub struct Endpoints {
    pub api: String,
    pub media: String,
    pub gateway: String,
    /// Serves standard emoji images; older instances may not list one.
    #[serde(default)]
    pub static_cdn: Option<String>,
}

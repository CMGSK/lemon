use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};

use crate::id::{RoleId, UserId};

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Permissions: u64 {
        const ADMINISTRATOR = 1 << 3;
        const MANAGE_MESSAGES = 1 << 13;
        const MENTION_EVERYONE = 1 << 17;
        const MANAGE_EXPRESSIONS = 1 << 30;
        const CREATE_EXPRESSIONS = 1 << 43;
        const _ = !0;
    }
}

impl<'de> Deserialize<'de> for Permissions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(PermissionsVisitor)
            .map(Self::from_bits_retain)
    }
}

struct PermissionsVisitor;

impl Visitor<'_> for PermissionsVisitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a permission bitfield as a decimal string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<u64, E> {
        value.parse().map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<u64, E> {
        Ok(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwriteTarget {
    Role(RoleId),
    Member(UserId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "WireOverwrite")]
pub struct PermissionOverwrite {
    pub target: OverwriteTarget,
    pub allow: Permissions,
    pub deny: Permissions,
}

impl PermissionOverwrite {
    pub fn apply(&self, permissions: Permissions) -> Permissions {
        (permissions - self.deny) | self.allow
    }
}

#[derive(Deserialize)]
struct WireOverwrite {
    id: RoleId,
    #[serde(rename = "type")]
    kind: u8,
    #[serde(default)]
    allow: Option<Permissions>,
    #[serde(default)]
    deny: Option<Permissions>,
}

impl TryFrom<WireOverwrite> for PermissionOverwrite {
    type Error = String;

    fn try_from(wire: WireOverwrite) -> Result<Self, String> {
        let target = match wire.kind {
            0 => OverwriteTarget::Role(wire.id),
            1 => OverwriteTarget::Member(UserId::new(wire.id.get())),
            other => return Err(format!("unknown overwrite type {other}")),
        };
        Ok(Self {
            target,
            allow: wire.allow.unwrap_or_default(),
            deny: wire.deny.unwrap_or_default(),
        })
    }
}

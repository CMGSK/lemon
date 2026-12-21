//! Permission bitfields, which the wire carries as decimal strings, and the
//! per-channel overwrites that adjust them.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};

use crate::id::{RoleId, UserId};

bitflags::bitflags! {
    /// What a member may do. Bits this client has no name for are kept.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Permissions: u64 {
        const ADMINISTRATOR = 1 << 3;
        /// Delete others' messages.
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

/// Whom a channel overwrite applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwriteTarget {
    Role(RoleId),
    Member(UserId),
}

/// Bits a channel grants or takes away from one role or member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "WireOverwrite")]
pub struct PermissionOverwrite {
    pub target: OverwriteTarget,
    pub allow: Permissions,
    pub deny: Permissions,
}

impl PermissionOverwrite {
    /// `permissions` with this overwrite applied.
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

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    proptest! {
        #[test]
        fn every_bit_survives_the_wire(bits: u64) {
            let parsed: Permissions = serde_json::from_value(json!(bits.to_string())).unwrap();
            prop_assert_eq!(parsed.bits(), bits);
        }

        #[test]
        fn deny_then_allow(base: u64, allow: u64, deny: u64) {
            let overwrite = PermissionOverwrite {
                target: OverwriteTarget::Role(RoleId::new(1)),
                allow: Permissions::from_bits_retain(allow),
                deny: Permissions::from_bits_retain(deny),
            };
            let applied = overwrite.apply(Permissions::from_bits_retain(base));
            prop_assert_eq!(applied.bits(), (base & !deny) | allow);
        }
    }

    #[test]
    fn malformed_bits_are_an_error() {
        for raw in [json!("12x"), json!(""), json!(-1), json!(null)] {
            assert!(serde_json::from_value::<Permissions>(raw).is_err());
        }
    }

    #[test]
    fn overwrites_name_a_role_or_a_member() {
        let parsed: Vec<PermissionOverwrite> = serde_json::from_value(json!([
            {"id": "100", "type": 0, "allow": "1024", "deny": "0"},
            {"id": "7", "type": 1, "allow": null, "deny": "2048"},
        ]))
        .unwrap();
        assert_eq!(parsed[0].target, OverwriteTarget::Role(RoleId::new(100)));
        assert_eq!(parsed[0].allow.bits(), 1024);
        assert_eq!(parsed[1].target, OverwriteTarget::Member(UserId::new(7)));
        assert_eq!(parsed[1].deny.bits(), 2048);
        assert!(parsed[1].allow.is_empty());

        let unknown = json!({"id": "1", "type": 2, "allow": "0", "deny": "0"});
        assert!(serde_json::from_value::<PermissionOverwrite>(unknown).is_err());
    }
}

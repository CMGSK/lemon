//! Snowflake ids: 64-bit numbers whose high bits count milliseconds since
//! the start of 2015, so they sort by creation time. The wire carries them as
//! decimal strings.

use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The start of 2015, which ids count milliseconds from.
const FLUXER_EPOCH: i64 = 1_420_070_400_000;

macro_rules! snowflake {
    ($($(#[$meta:meta])* $name:ident;)+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            pub const fn new(id: u64) -> Self {
                Self(id)
            }

            pub const fn get(self) -> u64 {
                self.0
            }

            /// When the object was made, which its id starts with.
            pub fn created_at(self) -> Option<jiff::Timestamp> {
                created_at(self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = ParseIntError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                s.parse().map(Self)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                deserializer.deserialize_any(SnowflakeVisitor).map(Self)
            }
        }
    )+};
}

snowflake! {
    GuildId;
    ChannelId;
    UserId;
    MessageId;
    RoleId;
}

impl RoleId {
    /// The @everyone role, whose id is its guild's.
    pub const fn everyone(guild: GuildId) -> Self {
        Self(guild.0)
    }
}

fn created_at(id: u64) -> Option<jiff::Timestamp> {
    let millis = i64::try_from(id >> 22).ok()? + FLUXER_EPOCH;
    jiff::Timestamp::from_millisecond(millis).ok()
}

/// Takes the decimal string the API sends, or a bare number.
struct SnowflakeVisitor;

impl Visitor<'_> for SnowflakeVisitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a snowflake id as a decimal string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<u64, E> {
        value.parse().map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<u64, E> {
        Ok(value)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<u64, E> {
        u64::try_from(value).map_err(E::custom)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    proptest! {
        #[test]
        fn wire_form_round_trips(raw: u64) {
            let id = UserId::new(raw);
            let wire = serde_json::to_value(id).unwrap();
            prop_assert_eq!(&wire, &json!(raw.to_string()));
            prop_assert_eq!(serde_json::from_value::<UserId>(wire).unwrap(), id);
            prop_assert_eq!(id.to_string().parse::<UserId>().unwrap(), id);
        }

        #[test]
        fn ids_sort_by_value_not_by_text(a: u64, b: u64) {
            prop_assert_eq!(MessageId::new(a).cmp(&MessageId::new(b)), a.cmp(&b));
        }
    }

    #[test]
    fn numbers_parse_too() {
        let id: GuildId = serde_json::from_value(json!(42)).unwrap();
        assert_eq!(id, GuildId::new(42));
    }

    #[test]
    fn junk_is_an_error() {
        for raw in [
            json!("g1"),
            json!(""),
            json!(-1),
            json!("18446744073709551616"),
        ] {
            assert!(serde_json::from_value::<ChannelId>(raw).is_err());
        }
    }

    #[test]
    fn created_at_reads_the_timestamp() {
        // 175928847299117063 was made 2016-04-30T11:18:25.796Z.
        let at = UserId::new(175_928_847_299_117_063).created_at().unwrap();
        assert_eq!(at.as_millisecond(), 1_462_015_105_796);
    }
}

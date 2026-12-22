use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

// 2015-01-01 in Unix milliseconds.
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
    pub const fn everyone(guild: GuildId) -> Self {
        Self(guild.0)
    }
}

fn created_at(id: u64) -> Option<jiff::Timestamp> {
    let millis = i64::try_from(id >> 22).ok()? + FLUXER_EPOCH;
    jiff::Timestamp::from_millisecond(millis).ok()
}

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
    use serde_json::json;

    use super::*;

    #[test]
    fn an_id_too_large_for_a_json_number_survives_as_a_string() {
        let id = UserId::new(u64::MAX);
        let wire = serde_json::to_value(id).unwrap();
        assert_eq!(wire, json!("18446744073709551615"));
        assert_eq!(serde_json::from_value::<UserId>(wire).unwrap(), id);
        assert_eq!(id.to_string().parse::<UserId>().unwrap(), id);
    }

    #[test]
    fn numbers_parse_too() {
        let id: GuildId = serde_json::from_value(json!(42)).unwrap();
        assert_eq!(id, GuildId::new(42));
    }

    #[test]
    fn created_at_reads_the_timestamp() {
        let at = UserId::new(175_928_847_299_117_063).created_at().unwrap();
        assert_eq!(at.as_millisecond(), 1_462_015_105_796);
    }
}

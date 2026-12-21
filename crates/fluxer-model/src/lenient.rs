//! Reading what Fluxer sends without failing on the parts this client does
//! not understand.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

/// Fluxer sends `null` for empty optional fields.
pub(crate) fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// Drops the items this client cannot read, so one odd entry never hides
/// the rest.
pub(crate) fn list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let values: Option<Vec<serde_json::Value>> = Option::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .flatten()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

/// Reads a value this client cannot parse as its default, so one odd field
/// never hides the object around it.
pub(crate) fn unreadable_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

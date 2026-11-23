//! Identifiers: object ids as `urn:uuid:` and bare device ids.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

const URN_PREFIX: &str = "urn:uuid:";

/// Error when reading an id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdError(String);

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid id: {}", self.0)
    }
}

impl std::error::Error for IdError {}

/// Parses only the hyphenated form with 36 characters, in upper or lower case.
fn parse_hyphenated(text: &str) -> Result<Uuid, IdError> {
    // `Uuid::parse_str` also takes the simple, braced and URN forms; with 36 characters
    // only the hyphenated form is left.
    if text.len() != 36 {
        return Err(IdError(format!("expected a hyphenated UUID, got {text:?}")));
    }
    Uuid::parse_str(text).map_err(|err| IdError(format!("{text:?}: {err}")))
}

/// Id of an object in the log (annotation, anchor, document, ...), written as
/// `urn:uuid:<uuid>` in lower case. Reading also takes upper-case hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(Uuid);

impl ObjectId {
    /// Wraps a UUID.
    #[must_use]
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The UUID inside.
    #[must_use]
    pub const fn as_uuid(&self) -> &Uuid {
        &self.0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{URN_PREFIX}{}", self.0.hyphenated())
    }
}

impl FromStr for ObjectId {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let rest = text
            .strip_prefix(URN_PREFIX)
            .ok_or_else(|| IdError(format!("{text:?} does not start with {URN_PREFIX}")))?;
        parse_hyphenated(rest).map(Self)
    }
}

impl Serialize for ObjectId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Id of a device, written as a bare UUID in lower case (in the clock and in file names).
/// Reading also takes upper-case hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(Uuid);

impl DeviceId {
    /// Wraps a UUID.
    #[must_use]
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The UUID inside.
    #[must_use]
    pub const fn as_uuid(&self) -> &Uuid {
        &self.0
    }

    /// The same id as object id (`urn:uuid:`), as annotations carry it in `aa:device`.
    #[must_use]
    pub const fn to_urn(&self) -> ObjectId {
        ObjectId(self.0)
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

impl FromStr for DeviceId {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_hyphenated(text).map(Self)
    }
}

impl Serialize for DeviceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_id_reads_upper_case_and_writes_lower_case() {
        let id: ObjectId = "urn:uuid:01937C1E-7A2B-7C3D-9E8F-0A1B2C3D4E5F"
            .parse()
            .expect("id");
        assert_eq!(
            id.to_string(),
            "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
        );
    }

    #[test]
    fn object_id_rejects_other_forms() {
        for text in [
            "01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
            "urn:uuid:01937c1e7a2b7c3d9e8f0a1b2c3d4e5f",
            "urn:uuid:{01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f}",
            "URN:UUID:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
            "urn:uuid:urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
        ] {
            assert!(text.parse::<ObjectId>().is_err(), "{text}");
        }
    }

    #[test]
    fn device_id_is_bare_and_converts_to_urn() {
        let device: DeviceId = "01937B00-0000-7000-8000-00000000000A"
            .parse()
            .expect("device");
        assert_eq!(device.to_string(), "01937b00-0000-7000-8000-00000000000a");
        assert_eq!(
            device.to_urn().to_string(),
            "urn:uuid:01937b00-0000-7000-8000-00000000000a"
        );
        assert!(
            "urn:uuid:01937b00-0000-7000-8000-00000000000a"
                .parse::<DeviceId>()
                .is_err()
        );
    }

    #[test]
    fn device_ids_order_by_bytes() {
        let small: DeviceId = "01937b00-0000-7000-8000-00000000000a"
            .parse()
            .expect("small");
        let large: DeviceId = "01937b00-0000-7000-8000-0000000000a0"
            .parse()
            .expect("large");
        assert!(small < large);
    }
}

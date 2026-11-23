//! Anchor: where a markup lies in one version of the file (data concept, 5.2).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::annotation::text_enum;
use crate::id::ObjectId;
use crate::serde_util::{whole_u32, whole_u32_pair};

/// Namespace of the UUIDv5 that names an anchor after its annotation and file version.
pub const ANCHOR_NAMESPACE: Uuid = Uuid::from_u128(0xc6ee_eb3a_6048_40b2_87ff_6b94_0575_c3a0);

text_enum! {
    /// How an anchor came about.
    AnchorSource {
        /// When marking.
        Created => "created",
        /// When anchoring again in a new version of the file.
        Reanchored => "reanchored",
    }
}

/// The place of an annotation in one version of the file, as stored in a `put` line of
/// type `anchor`. Its id follows from annotation and version ([`Anchor::object_id`]), so
/// two devices that compute the same anchor write the same object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    /// The annotation this anchor belongs to.
    pub annotation: ObjectId,
    /// SHA-256 of the file version, 64 hex digits in lower case.
    pub sha256: String,
    /// Page index in this version, from 0.
    #[serde(deserialize_with = "whole_u32")]
    pub page: u32,
    /// Quadrilaterals as PDF QuadPoints `[x1, y1, x2, y2, x3, y3, x4, y4]` in PDF points
    /// in the coordinate system of the page (origin bottom left, without page rotation).
    pub quads: Vec<[f64; 8]>,
    /// Start and end (exclusive) in the page text of the engine.
    #[serde(deserialize_with = "whole_u32_pair")]
    pub chars: [u32; 2],
    /// Engine and version that computed the anchor, for example `chromium/8165`.
    pub engine: String,
    /// When marking or when anchoring again.
    pub source: AnchorSource,
    /// Fields of a newer version, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why an anchor is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidAnchor(pub String);

impl fmt::Display for InvalidAnchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid anchor: {}", self.0)
    }
}

impl std::error::Error for InvalidAnchor {}

impl Anchor {
    /// Id of the anchor: UUIDv5 in [`ANCHOR_NAMESPACE`] of
    /// `<annotation uuid in lower case>:<sha256>`.
    #[must_use]
    pub fn object_id(&self) -> ObjectId {
        Self::id_for(self.annotation, &self.sha256)
    }

    /// Id of the anchor of `annotation` in the file version `sha256`.
    #[must_use]
    pub fn id_for(annotation: ObjectId, sha256: &str) -> ObjectId {
        let name = format!("{}:{sha256}", annotation.as_uuid().hyphenated());
        ObjectId::from_uuid(Uuid::new_v5(&ANCHOR_NAMESPACE, name.as_bytes()))
    }

    /// Checks the rules the types alone do not express.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidAnchor> {
        let hash_ok = self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !hash_ok {
            return Err(InvalidAnchor(format!(
                "sha256 {:?} is not 64 hex digits in lower case",
                self.sha256
            )));
        }
        if self.quads.is_empty() {
            return Err(InvalidAnchor("no quads".into()));
        }
        if self.quads.iter().flatten().any(|v| !v.is_finite()) {
            return Err(InvalidAnchor("quad with a value that is not finite".into()));
        }
        let [start, end] = self.chars;
        if start > end {
            return Err(InvalidAnchor(format!(
                "chars start {start} after end {end}"
            )));
        }
        if self.engine.is_empty() {
            return Err(InvalidAnchor("empty engine".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_fixed_by_annotation_and_version() {
        let annotation: ObjectId = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
            .parse()
            .expect("annotation");
        let sha = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let id = Anchor::id_for(annotation, sha);
        assert_eq!(
            id.to_string(),
            "urn:uuid:5e3cd6e6-95e0-56b0-bc29-a3dce8db68ad",
            "fixed value; a change breaks anchors written before"
        );
        // Upper-case input gives the same id.
        let upper: ObjectId = "urn:uuid:01937C1E-7A2B-7C3D-9E8F-0A1B2C3D4E5F"
            .parse()
            .expect("upper");
        assert_eq!(Anchor::id_for(upper, sha), id);
        let other = Anchor::id_for(
            annotation,
            "0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert_ne!(other, id);
    }
}

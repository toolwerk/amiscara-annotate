//! Reading position: where a device left a document, as lines of type `readpos` (data
//! concept, sections 6.2 and 6.3).
//!
//! Every device has one object per document. Its id follows from document and device
//! ([`ReadPos::id_for`]), so only that device ever writes it; it writes it as a whole
//! (`put`). The position shown is the latest over all devices ([`latest`]).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::annotation::text_enum;
use crate::id::{DeviceId, ObjectId};
use crate::merge::{ObjectState, ObjectStatus};
use crate::serde_util::whole_u32;

/// Namespace of the UUIDv5 that names a reading position after its document and device.
pub const READPOS_NAMESPACE: Uuid = Uuid::from_u128(0x5d3c_9a4e_2b71_4f08_9c6d_e1a2_b3f4_0718);

/// Field with the page; its time is the time of the position.
pub const READPOS_PAGE: &str = "page";

text_enum! {
    /// How the pages stood when the position was written.
    ReadView {
        /// All pages below each other, scrolled.
        Continuous => "continuous",
        /// All pages side by side, scrolled sideways.
        ContinuousHorizontal => "continuous_horizontal",
        /// One page at a time, flipped.
        SinglePage => "single_page",
        /// Two pages side by side, flipped.
        TwoPages => "two_pages",
    }
}

/// A reading position as stored in a `put` line of type `readpos`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadPos {
    /// Page at the leading edge of the view, counted from 1 like the page selector.
    #[serde(deserialize_with = "whole_u32")]
    pub page: u32,
    /// Leading edge of the view inside the page, 0 to 1, along the axis of `view`: the top
    /// edge in heights of the page, side by side the left edge in widths of the page.
    pub offset: f64,
    /// How the pages stood.
    pub view: ReadView,
    /// Fields of a newer version, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why a reading position is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidReadPos(pub String);

impl fmt::Display for InvalidReadPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid reading position: {}", self.0)
    }
}

impl std::error::Error for InvalidReadPos {}

fn invalid(text: impl Into<String>) -> InvalidReadPos {
    InvalidReadPos(text.into())
}

fn check_page(page: u32) -> Result<(), InvalidReadPos> {
    if page == 0 {
        return Err(invalid("page 0, pages count from 1"));
    }
    Ok(())
}

fn check_offset(offset: f64) -> Result<(), InvalidReadPos> {
    if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
        return Err(invalid(format!("offset {offset} outside 0 to 1")));
    }
    Ok(())
}

impl ReadPos {
    /// Id of the position of `device` in `doc`: UUIDv5 in [`READPOS_NAMESPACE`] of
    /// `<document uuid in lower case>/<device uuid in lower case>`.
    #[must_use]
    pub fn id_for(doc: ObjectId, device: DeviceId) -> ObjectId {
        let name = format!("{}/{device}", doc.as_uuid().hyphenated());
        ObjectId::from_uuid(Uuid::new_v5(&READPOS_NAMESPACE, name.as_bytes()))
    }

    /// The position a state holds, if it has one that reads and follows the rules (a
    /// compacted state of another device may bring one a line could not).
    #[must_use]
    pub fn of(state: &ObjectState) -> Option<Self> {
        let fields = state.fields()?;
        let position: Self = serde_json::from_value(Value::Object(fields)).ok()?;
        position.validate().is_ok().then_some(position)
    }

    /// Checks the rules the types alone do not express.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidReadPos> {
        check_page(self.page)?;
        check_offset(self.offset)
    }

    /// Checks `data` of a `patch` of a reading position: `page`, `offset` and `view` as in
    /// a `put`, none of them `null`. Unknown fields pass.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate_patch(data: &Map<String, Value>) -> Result<(), InvalidReadPos> {
        if let Some(value) = data.get(READPOS_PAGE) {
            // As in a `put`: a whole number, also written as `12.0`.
            #[derive(Deserialize)]
            struct Page(#[serde(deserialize_with = "whole_u32")] u32);
            let Page(page) = Page::deserialize(value)
                .map_err(|_| invalid(format!("page {value} is no whole number")))?;
            check_page(page)?;
        }
        if let Some(value) = data.get("offset") {
            let offset = value
                .as_f64()
                .ok_or_else(|| invalid(format!("offset {value} is no number")))?;
            check_offset(offset)?;
        }
        if let Some(value) = data.get("view")
            && !value.is_string()
        {
            return Err(invalid(format!("view {value} is no text")));
        }
        Ok(())
    }
}

/// The latest live reading position among `states` that reads ([`ReadPos::of`]), by the
/// time its page was set; that time names the device that wrote it. `None` without one.
#[must_use]
pub fn latest<'a>(states: impl IntoIterator<Item = &'a ObjectState>) -> Option<&'a ObjectState> {
    states
        .into_iter()
        .filter(|state| state.status() == ObjectStatus::Live && ReadPos::of(state).is_some())
        .filter_map(|state| state.field_time(READPOS_PAGE).map(|hlc| (hlc, state)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, state)| state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(page: u32, offset: f64) -> ReadPos {
        ReadPos {
            page,
            offset,
            view: ReadView::Continuous,
            extra: Map::new(),
        }
    }

    #[test]
    fn page_and_offset_follow_the_rules() {
        assert!(pos(1, 0.0).validate().is_ok());
        assert!(pos(80, 1.0).validate().is_ok());
        assert!(pos(0, 0.5).validate().is_err());
        assert!(pos(3, -0.1).validate().is_err());
        assert!(pos(3, 1.5).validate().is_err());
        assert!(pos(3, f64::NAN).validate().is_err());
    }

    #[test]
    fn patch_checks_known_fields() {
        let check = |value: Value| {
            let Value::Object(data) = value else {
                return Err(invalid("no object"));
            };
            ReadPos::validate_patch(&data)
        };
        assert!(check(serde_json::json!({"page": 12})).is_ok());
        assert!(check(serde_json::json!({"offset": 0.25, "view": "two_pages", "neu": 1})).is_ok());
        assert!(check(serde_json::json!({"page": 0})).is_err());
        assert!(check(serde_json::json!({"page": null})).is_err());
        assert!(check(serde_json::json!({"page": 1.5})).is_err());
        assert!(
            check(serde_json::json!({"page": 12.0})).is_ok(),
            "as in a put"
        );
        assert!(check(serde_json::json!({"offset": 2})).is_err());
        assert!(check(serde_json::json!({"view": null})).is_err());
    }

    #[test]
    fn id_depends_on_document_and_device() -> Result<(), crate::id::IdError> {
        let doc: ObjectId = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b".parse()?;
        let other: ObjectId = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6c".parse()?;
        let mac: DeviceId = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e".parse()?;
        let ipad: DeviceId = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8f".parse()?;
        assert_eq!(ReadPos::id_for(doc, mac), ReadPos::id_for(doc, mac));
        assert_ne!(ReadPos::id_for(doc, mac), ReadPos::id_for(doc, ipad));
        assert_ne!(ReadPos::id_for(doc, mac), ReadPos::id_for(other, mac));
        Ok(())
    }
}

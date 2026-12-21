//! Settings of a library: what every device of a library shares, as lines of type
//! `library` (data concept, section 3).
//!
//! The object has the id of the library, `urn:uuid:<id from library.json>`. Its fields are
//! merged one by one like those of any other object ([`crate::merge`]): `colors` is one
//! field, so changing the meanings on two devices at the same time keeps one list as a
//! whole. Further settings (limit for AI) come as new optional fields without a new format
//! version, as `embed_device` (#48) and `auto_embed` (#49) did.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::serde_util::not_null;

/// Field of the library settings with the colors and their meanings.
pub const COLORS: &str = "colors";

/// Field of the library settings with the embedding device (data concept 5.4, #48).
pub const EMBED_DEVICE: &str = "embed_device";

/// Field of the library settings whether the embedding device embeds when a document closes
/// (data concept 5.4, #49).
pub const AUTO_EMBED: &str = "auto_embed";

/// Most colors a library has.
pub const MAX_COLORS: usize = 12;

/// Longest meaning of a color, in characters.
pub const MAX_MEANING_CHARS: usize = 100;

/// Settings of a library as stored in a `put` line of type `library`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySettings {
    /// The colors of the markups, in the order the app offers them, each with an optional
    /// meaning (data concept, section 3; concept, section 6.2).
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub colors: Option<Vec<ColorMeaning>>,
    /// The device that embeds into the files of the library (data concept 5.4, #48): its
    /// id as a hyphenated UUID in lower case. Missing: the device that created the library.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub embed_device: Option<String>,
    /// Whether the embedding device embeds into the file of a document when it is closed
    /// (data concept 5.4, #49). Missing: no.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_embed: Option<bool>,
    /// Fields of a newer version, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One color of the library and what it means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorMeaning {
    /// Color as `#RRGGBB`.
    pub color: String,
    /// Meaning, for example `Wichtig`; missing for a color without one.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub meaning: Option<String>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why library settings are invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidLibrary(pub String);

impl fmt::Display for InvalidLibrary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid library settings: {}", self.0)
    }
}

impl std::error::Error for InvalidLibrary {}

fn invalid(text: impl Into<String>) -> InvalidLibrary {
    InvalidLibrary(text.into())
}

/// Whether `text` is a color as `#RRGGBB`, hex digits in either case.
#[must_use]
pub fn is_color(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

/// Whether `text` is a device id as the format writes it: a hyphenated UUID in lower case.
fn is_device_id(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        })
}

fn validate_embed_device(device: &str) -> Result<(), InvalidLibrary> {
    if is_device_id(device) {
        Ok(())
    } else {
        Err(invalid(format!(
            "{EMBED_DEVICE} {device:?} is no device id in lower case"
        )))
    }
}

/// 1 to [`MAX_COLORS`] colors as `#RRGGBB`, none twice (in any case), each meaning 1 to
/// [`MAX_MEANING_CHARS`] characters.
fn validate_colors(colors: &[ColorMeaning]) -> Result<(), InvalidLibrary> {
    if colors.is_empty() || colors.len() > MAX_COLORS {
        return Err(invalid(format!(
            "{} colors, 1 to {MAX_COLORS} allowed",
            colors.len()
        )));
    }
    let mut seen = HashSet::new();
    for entry in colors {
        if !is_color(&entry.color) {
            return Err(invalid(format!("color {:?} is not #RRGGBB", entry.color)));
        }
        if !seen.insert(entry.color.to_ascii_uppercase()) {
            return Err(invalid(format!("color {} twice", entry.color)));
        }
        if let Some(meaning) = &entry.meaning {
            let chars = meaning.chars().count();
            if chars == 0 || chars > MAX_MEANING_CHARS {
                return Err(invalid(format!(
                    "meaning of {} has {chars} characters, 1 to {MAX_MEANING_CHARS} allowed",
                    entry.color
                )));
            }
        }
    }
    Ok(())
}

impl LibrarySettings {
    /// Checks the rules the types alone do not express.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidLibrary> {
        if let Some(colors) = &self.colors {
            validate_colors(colors)?;
        }
        if let Some(device) = &self.embed_device {
            validate_embed_device(device)?;
        }
        Ok(())
    }

    /// Checks `data` of a `patch` of the library settings: `colors` as above or `null`
    /// (removed), `embed_device` as above and `auto_embed` as a bool, both never `null`.
    /// Unknown fields pass.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate_patch(data: &Map<String, Value>) -> Result<(), InvalidLibrary> {
        if let Some(value) = data.get(COLORS)
            && !value.is_null()
        {
            let colors = Vec::<ColorMeaning>::deserialize(value)
                .map_err(|err| invalid(format!("{COLORS}: {err}")))?;
            validate_colors(&colors)?;
        }
        if let Some(value) = data.get(EMBED_DEVICE) {
            // Never removed: the last switch counts.
            let device = value
                .as_str()
                .ok_or_else(|| invalid(format!("{EMBED_DEVICE} is no text")))?;
            validate_embed_device(device)?;
        }
        if let Some(value) = data.get(AUTO_EMBED)
            && !value.is_boolean()
        {
            return Err(invalid(format!("{AUTO_EMBED} is no bool")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(color: &str, meaning: Option<&str>) -> ColorMeaning {
        ColorMeaning {
            color: color.into(),
            meaning: meaning.map(Into::into),
            extra: Map::new(),
        }
    }

    #[test]
    fn colors_follow_the_rules() {
        let ok = |colors: Vec<ColorMeaning>| {
            LibrarySettings {
                colors: Some(colors),
                embed_device: None,
                auto_embed: None,
                extra: Map::new(),
            }
            .validate()
        };
        assert!(
            ok(vec![
                color("#FFD60A", Some("Wichtig")),
                color("#bf5af2", None)
            ])
            .is_ok()
        );
        assert!(ok(vec![]).is_err(), "empty");
        assert!(ok(vec![color("#FFD60", None)]).is_err(), "short");
        assert!(ok(vec![color("FFD60AA", None)]).is_err(), "no #");
        assert!(ok(vec![color("#FFD60G", None)]).is_err(), "no hex");
        assert!(
            ok(vec![color("#ffd60a", None), color("#FFD60A", None)]).is_err(),
            "twice in other case"
        );
        assert!(
            ok(vec![color("#FFD60A", Some(""))]).is_err(),
            "empty meaning"
        );
        assert!(ok(vec![color("#FFD60A", Some(&"ä".repeat(MAX_MEANING_CHARS)))]).is_ok());
        assert!(
            ok(vec![color(
                "#FFD60A",
                Some(&"ä".repeat(MAX_MEANING_CHARS + 1))
            )])
            .is_err()
        );
        let many = (0..=MAX_COLORS)
            .map(|i| color(&format!("#0000{i:02X}"), None))
            .collect::<Vec<_>>();
        assert!(ok(many[..MAX_COLORS].to_vec()).is_ok());
        assert!(ok(many).is_err(), "too many");
        assert!(LibrarySettings::default_empty().validate().is_ok());
    }

    #[test]
    fn unknown_fields_are_kept() {
        let text =
            r##"{"colors":[{"color":"#0A84FF","meaning":"Frage","aa:icon":"?"}],"aa:ai_limit":3}"##;
        let settings: LibrarySettings = serde_json::from_str(text).expect("settings");
        assert_eq!(settings.extra.get("aa:ai_limit"), Some(&Value::from(3)));
        assert_eq!(serde_json::to_string(&settings).expect("json"), text);
    }

    #[test]
    fn a_patch_may_remove_the_colors() {
        let patch = |text: &str| {
            let data: Map<String, Value> = serde_json::from_str(text).expect("data");
            LibrarySettings::validate_patch(&data)
        };
        assert!(patch(r#"{"colors":null}"#).is_ok());
        assert!(patch(r#"{"aa:other":1}"#).is_ok());
        assert!(patch(r##"{"colors":[{"color":"#FF453A"}]}"##).is_ok());
        assert!(patch(r#"{"colors":[]}"#).is_err());
        assert!(patch(r#"{"colors":"rot"}"#).is_err());
    }

    #[test]
    fn the_embedding_device_is_a_device_id_in_lower_case() {
        let patch = |text: &str| {
            let data: Map<String, Value> = serde_json::from_str(text).expect("data");
            LibrarySettings::validate_patch(&data)
        };
        let id = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e";
        assert!(patch(&format!(r#"{{"embed_device":"{id}"}}"#)).is_ok());
        assert!(patch(r#"{"embed_device":null}"#).is_err(), "removed");
        assert!(
            patch(&format!(r#"{{"embed_device":"{}"}}"#, id.to_uppercase())).is_err(),
            "upper case"
        );
        assert!(
            patch(&format!(r#"{{"embed_device":"urn:uuid:{id}"}}"#)).is_err(),
            "urn"
        );
        let settings: LibrarySettings =
            serde_json::from_str(&format!(r#"{{"embed_device":"{id}"}}"#)).expect("settings");
        assert!(settings.validate().is_ok());
        assert!(serde_json::from_str::<LibrarySettings>(r#"{"embed_device":null}"#).is_err());
        let wrong = LibrarySettings {
            embed_device: Some("01937B00-4A5E-7B1C-8D2E-3F4A5B6C7D8E".into()),
            ..LibrarySettings::default_empty()
        };
        assert!(wrong.validate().is_err());
    }

    #[test]
    fn embedding_on_close_is_a_bool() {
        let patch = |text: &str| {
            let data: Map<String, Value> = serde_json::from_str(text).expect("data");
            LibrarySettings::validate_patch(&data)
        };
        assert!(patch(r#"{"auto_embed":true}"#).is_ok());
        assert!(patch(r#"{"auto_embed":false}"#).is_ok());
        assert!(patch(r#"{"auto_embed":null}"#).is_err(), "removed");
        assert!(patch(r#"{"auto_embed":1}"#).is_err());
        let text = r#"{"auto_embed":true}"#;
        let settings: LibrarySettings = serde_json::from_str(text).expect("settings");
        assert_eq!(settings.auto_embed, Some(true));
        assert_eq!(serde_json::to_string(&settings).expect("json"), text);
        assert!(serde_json::from_str::<LibrarySettings>(r#"{"auto_embed":null}"#).is_err());
    }

    impl LibrarySettings {
        fn default_empty() -> Self {
            Self {
                colors: None,
                embed_device: None,
                auto_embed: None,
                extra: Map::new(),
            }
        }
    }
}

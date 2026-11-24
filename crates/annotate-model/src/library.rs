//! Settings of a library: what every device of a library shares, as lines of type
//! `library` (data concept, section 3).
//!
//! The object has the id of the library, `urn:uuid:<id from library.json>`. Its fields are
//! merged one by one like those of any other object ([`crate::merge`]): `colors` is one
//! field, so changing the meanings on two devices at the same time keeps one list as a
//! whole. Further settings (limit for AI, embedding device) come as new optional fields
//! without a new format version.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::serde_util::not_null;

/// Field of the library settings with the colors and their meanings.
pub const COLORS: &str = "colors";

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
        Ok(())
    }

    /// Checks `data` of a `patch` of the library settings: `colors` as above or `null`
    /// (removed). Unknown fields pass.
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

    impl LibrarySettings {
        fn default_empty() -> Self {
            Self {
                colors: None,
                extra: Map::new(),
            }
        }
    }
}

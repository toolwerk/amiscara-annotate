//! Document: what the app knows about one PDF of the library, under its document id
//! (data concept, section 4).
//!
//! Companion data hangs on the document id, not on the path. The fields here let the
//! store find a document again after it was renamed, moved, copied or changed; the
//! search itself is in `annotate-store`. Two ids for the same file (two devices took up
//! the same new PDF offline) are joined with `alias`: the larger id points to the
//! smaller one, which counts. In the merge `alias` keeps the smallest id it ever saw,
//! whatever the time, and `versions` is a set like the tags of an annotation
//! ([`crate::merge`]).

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::id::ObjectId;
use crate::serde_util::{not_null, whole_u32, whole_u64};

/// Key in the info dictionary of a PDF that holds the embedded document id, written as
/// `urn:uuid:<uuid>` (data concept, section 4; written by embedding, #45).
pub const EMBEDDED_ID_KEY: &str = "AmiscaraDocID";

/// Field of a document with the known versions of the file, a set of SHA-256.
pub const VERSIONS: &str = "versions";

/// Field of a document that points to the document id that counts.
pub const ALIAS: &str = "alias";

/// Longest PDF document id in bytes; written as twice as many hex digits.
pub const MAX_PDF_ID_BYTES: usize = 256;

/// One document as stored in a `put` line of type `document`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// SHA-256 of the file as last seen, 64 hex digits in lower case.
    pub sha256: String,
    /// Size of the file in bytes.
    #[serde(deserialize_with = "whole_u64")]
    pub size: u64,
    /// Number of pages.
    #[serde(deserialize_with = "whole_u32")]
    pub pages: u32,
    /// First part of `/ID` in the trailer, as hex digits in lower case.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub pdfid: Option<String>,
    /// Text fingerprint (SHA-256 in lower case), missing below 500 characters of text.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub fingerprint: Option<String>,
    /// SHA-256 of the versions that count as known: the first one and those the app wrote
    /// itself (embedding, forms, pages).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<String>,
    /// The smaller document id this one points to, if two ids name the same file.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub alias: Option<ObjectId>,
    /// Fields of a newer version, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why a document is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDocument(pub String);

impl fmt::Display for InvalidDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid document: {}", self.0)
    }
}

impl std::error::Error for InvalidDocument {}

fn invalid(text: impl Into<String>) -> InvalidDocument {
    InvalidDocument(text.into())
}

/// Whether `text` is a SHA-256 written as 64 hex digits in lower case.
#[must_use]
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && is_lower_hex(text)
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Writes bytes as hex digits in lower case, as `pdfid` holds the PDF document id.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing into a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// A path relative to the root of the library: not empty, parts separated by `/`, no
/// empty part, no `.` or `..`.
fn validate_path(path: &str) -> Result<(), InvalidDocument> {
    if path.is_empty() {
        return Err(invalid("empty path"));
    }
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(invalid(format!(
            "path {path:?} is not relative to the library"
        )));
    }
    Ok(())
}

fn validate_sha(key: &str, text: &str) -> Result<(), InvalidDocument> {
    if is_sha256(text) {
        Ok(())
    } else {
        Err(invalid(format!(
            "{key} {text:?} is not 64 hex digits in lower case"
        )))
    }
}

fn validate_pdfid(text: &str) -> Result<(), InvalidDocument> {
    let ok = !text.is_empty()
        && text.len().is_multiple_of(2)
        && text.len() <= 2 * MAX_PDF_ID_BYTES
        && is_lower_hex(text);
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "pdfid {text:?} is not 1 to {MAX_PDF_ID_BYTES} bytes as hex digits in lower case"
        )))
    }
}

fn validate_versions(versions: &[String]) -> Result<(), InvalidDocument> {
    let mut seen = HashSet::new();
    for version in versions {
        validate_sha(VERSIONS, version)?;
        if !seen.insert(version.as_str()) {
            return Err(invalid(format!("version {version} twice")));
        }
    }
    Ok(())
}

fn validate_alias(alias: ObjectId, id: ObjectId) -> Result<(), InvalidDocument> {
    if alias < id {
        Ok(())
    } else {
        Err(invalid(format!("alias {alias} is not smaller than {id}")))
    }
}

fn parse_field<T: serde::de::DeserializeOwned>(
    key: &str,
    value: &Value,
) -> Result<T, InvalidDocument> {
    T::deserialize(value).map_err(|err| invalid(format!("{key}: {err}")))
}

impl Document {
    /// Checks the rules the types alone do not express, for the document `id`.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self, id: ObjectId) -> Result<(), InvalidDocument> {
        validate_path(&self.path)?;
        validate_sha("sha256", &self.sha256)?;
        if let Some(pdfid) = &self.pdfid {
            validate_pdfid(pdfid)?;
        }
        if let Some(fingerprint) = &self.fingerprint {
            validate_sha("fingerprint", fingerprint)?;
        }
        validate_versions(&self.versions)?;
        if let Some(alias) = self.alias {
            validate_alias(alias, id)?;
        }
        Ok(())
    }

    /// Checks `data` of a `patch` of the document `id`: `path`, `sha256`, `size` and
    /// `pages` cannot be removed, the optional fields can (`null`). Unknown fields pass.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate_patch(data: &Map<String, Value>, id: ObjectId) -> Result<(), InvalidDocument> {
        for (key, value) in data {
            match key.as_str() {
                "path" => validate_path(&parse_field::<String>(key, value)?)?,
                "sha256" => validate_sha(key, &parse_field::<String>(key, value)?)?,
                "size" => {
                    let _: u64 = whole_u64(value).map_err(|err| invalid(format!("size: {err}")))?;
                }
                "pages" => {
                    let _: u32 =
                        whole_u32(value).map_err(|err| invalid(format!("pages: {err}")))?;
                }
                "pdfid" if !value.is_null() => validate_pdfid(&parse_field::<String>(key, value)?)?,
                "fingerprint" if !value.is_null() => {
                    validate_sha(key, &parse_field::<String>(key, value)?)?;
                }
                VERSIONS if !value.is_null() => {
                    validate_versions(&parse_field::<Vec<String>>(key, value)?)?;
                }
                ALIAS if !value.is_null() => validate_alias(parse_field(key, value)?, id)?,
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_lower_case_with_two_digits_per_byte() {
        assert_eq!(hex(&[0x00, 0x0a, 0xff]), "000aff");
        assert_eq!(hex(&[]), "");
    }

    #[test]
    fn paths_stay_inside_the_library() {
        for good in ["a.pdf", "Statistik/Skript Kapitel 1.pdf", "x/.y/z.pdf"] {
            assert!(validate_path(good).is_ok(), "{good}");
        }
        for bad in ["", "/a.pdf", "a//b.pdf", "a/", "../a.pdf", "a/./b.pdf"] {
            assert!(validate_path(bad).is_err(), "{bad}");
        }
    }
}

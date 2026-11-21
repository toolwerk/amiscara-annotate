//! Errors of a [`crate::PdfEngine`].

use std::fmt;

/// Error of an engine call. Carries only owned data, so it can cross a process boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The engine library could not be loaded.
    LibraryNotFound(String),
    /// The PDF file does not exist or cannot be read.
    FileNotFound,
    /// The data is not a readable PDF.
    InvalidPdf,
    /// The document needs a password, or the given password is wrong.
    Password,
    /// No open document has this id.
    UnknownDocument,
    /// The page index is not below the page count.
    PageOutOfRange,
    /// The tile request is out of bounds (size or scale).
    InvalidTile(String),
    /// Any other engine failure.
    Engine(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibraryNotFound(detail) => write!(f, "PDF engine library not found: {detail}"),
            Self::FileNotFound => f.write_str("PDF file not found"),
            Self::InvalidPdf => f.write_str("not a valid PDF"),
            Self::Password => f.write_str("password required or wrong"),
            Self::UnknownDocument => f.write_str("unknown document"),
            Self::PageOutOfRange => f.write_str("page index out of range"),
            Self::InvalidTile(detail) => write!(f, "invalid tile request: {detail}"),
            Self::Engine(detail) => write!(f, "PDF engine error: {detail}"),
        }
    }
}

impl std::error::Error for EngineError {}

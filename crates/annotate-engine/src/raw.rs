//! Two calls into PDFium that `pdfium-render` does not wrap: the first part of `/ID` in the
//! trailer and a text of the info dictionary by its key (data concept, section 4).
//!
//! Why unsafe code here: the document id (`/ID`) and the embedded id (`/AmiscaraDocID`)
//! are the two surest ways to find a document again after it was renamed, moved or
//! changed by another program. `pdfium-render` 0.9.5 offers neither (its metadata only
//! reads the standard keys), and the raw bindings it exposes are `unsafe fn`. This module
//! is the only place in the workspace that allows unsafe code; the crate denies it
//! everywhere else (`Cargo.toml`), and `CLAUDE.md` allows the exception only in the engine.
//! Each block calls PDFium with a document handle that lives as long as the borrowed
//! [`PdfDocument`] and with a buffer this module owns, of exactly the length passed.

#![allow(unsafe_code)]

use std::ptr;

use pdfium_render::prelude::{FPDF_FILEIDTYPE, PdfDocument, PdfiumLibraryBindingsAccessor};

/// `FILEIDTYPE_PERMANENT`: the first part of `/ID`, which most programs keep when they
/// change a file.
const FILEIDTYPE_PERMANENT: FPDF_FILEIDTYPE = 0;

/// Longest value read, in bytes. A longer `/ID` or info text counts as missing, so a
/// crafted PDF cannot make the engine allocate much.
const MAX_BYTES: usize = 64 * 1024;

/// The first part of `/ID` as bytes, `None` if the trailer has none or it is empty.
pub(crate) fn file_id(document: &PdfDocument<'_>) -> Option<Vec<u8>> {
    let bindings = document.bindings();
    let handle = bindings.get_handle_from_document(document);
    // SAFETY: `handle` belongs to `document`, which is borrowed for this call and thus
    // open. A null buffer of length 0 only asks for the length (bytes plus the NUL).
    let len = unsafe {
        bindings.FPDF_GetFileIdentifier(handle, FILEIDTYPE_PERMANENT, ptr::null_mut(), 0)
    };
    let size = usize::try_from(len)
        .ok()
        .filter(|size| *size <= MAX_BYTES)?;
    if size <= 1 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: as above; `buffer` is owned here and exactly `len` bytes long, PDFium
    // writes at most `len` bytes into it.
    let written = unsafe {
        bindings.FPDF_GetFileIdentifier(
            handle,
            FILEIDTYPE_PERMANENT,
            buffer.as_mut_ptr().cast(),
            len,
        )
    };
    if written != len {
        return None;
    }
    // The last byte is the NUL PDFium appends; bytes inside are part of the id.
    buffer.truncate(size - 1);
    Some(buffer)
}

/// The text under `key` in the info dictionary, `None` if the PDF has none, it is empty,
/// or it is no valid UTF-16. A key with a zero byte names no entry.
pub(crate) fn info_text(document: &PdfDocument<'_>, key: &str) -> Option<String> {
    // `pdfium-render` turns the key into a C string and panics on a zero byte.
    if key.contains('\0') {
        return None;
    }
    let bindings = document.bindings();
    let handle = bindings.get_handle_from_document(document);
    // SAFETY: `handle` belongs to the borrowed, open `document`. A null buffer of length 0
    // only asks for the length (UTF-16LE plus two zero bytes).
    let len = unsafe { bindings.FPDF_GetMetaText(handle, key, ptr::null_mut(), 0) };
    let size = usize::try_from(len)
        .ok()
        .filter(|size| *size <= MAX_BYTES)?;
    if size <= 2 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: as above; `buffer` is owned here and exactly `len` bytes long.
    let written =
        unsafe { bindings.FPDF_GetMetaText(handle, key, buffer.as_mut_ptr().cast(), len) };
    if written != len {
        return None;
    }
    let units: Vec<u16> = buffer
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16(&units).ok()?;
    (!text.is_empty()).then_some(text)
}

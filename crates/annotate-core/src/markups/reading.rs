//! Reading position across devices (#40; data concept, sections 6.2 and 6.3; `docs/store.md`,
//! section „Lesestelle“): every device writes where it left a document of the library as
//! its own object of type `readpos`, and the shell offers the latest over all devices.
//!
//! `reading.json` in the data folder ([`crate::reading`]) stays the fast local place of
//! this device, kept by the path of the file; the log holds what the other devices see.

use annotate_model::readpos::READPOS_PAGE;
use annotate_model::readpos::latest;
use annotate_model::{DeviceId, ObjectType, Op, ReadPos, ReadView};
use annotate_store::{Change, DeviceEntry, device_entry_path};
use serde_json::Map;

use super::{DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, to_map};
use crate::reading::ReadingView;

/// Smallest change of the place inside the page that is written when leaving a document.
pub const READING_OFFSET_STEP: f32 = 0.01;

/// Where this device stands in a document, as the shell reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReadPlace {
    /// Page at the leading edge of the view, index from 0.
    pub page: u32,
    /// Leading edge of the view inside the page, 0 to 1, along the axis of `view`.
    pub offset: f32,
    pub view: ReadingView,
}

/// The latest reading position of a document over all devices.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadingNews {
    /// Page index from 0.
    pub page: u32,
    /// Leading edge inside the page, 0 to 1, along the axis of `view`.
    pub offset: f32,
    /// How the pages stood there; `None` for a view of a newer version.
    pub view: Option<ReadingView>,
    /// The device that wrote it.
    pub device: DeviceId,
    /// Whether that is this device.
    pub own: bool,
    /// Platform from the entry of that device (`macos`, `ios`, ...); `None` if the entry is
    /// missing, evicted or not readable.
    pub platform: Option<String>,
    /// When it was written, milliseconds since 1970.
    pub time_ms: u64,
}

fn read_view(view: ReadingView) -> ReadView {
    match view {
        ReadingView::Continuous => ReadView::Continuous,
        ReadingView::ContinuousHorizontal => ReadView::ContinuousHorizontal,
        ReadingView::SinglePage => ReadView::SinglePage,
        ReadingView::TwoPages => ReadView::TwoPages,
    }
}

fn reading_view(view: &ReadView) -> Option<ReadingView> {
    match view {
        ReadView::Continuous => Some(ReadingView::Continuous),
        ReadView::ContinuousHorizontal => Some(ReadingView::ContinuousHorizontal),
        ReadView::SinglePage => Some(ReadingView::SinglePage),
        ReadView::TwoPages => Some(ReadingView::TwoPages),
        ReadView::Other(_) => None,
    }
}

/// `offset` as it is written: within 0 to 1, rounded to hundredths so a line stays short;
/// not finite gives 0.
fn written_offset(offset: f32) -> f64 {
    if !offset.is_finite() {
        return 0.0;
    }
    (f64::from(offset.clamp(0.0, 1.0)) * 100.0).round() / 100.0
}

impl LibraryMarkups {
    /// Writes where this device stands in the document of `handle`, as a `put` of its own
    /// reading position. A file that is no document yet becomes one (data concept,
    /// section 4). Written only:
    ///
    /// - without an own position yet, once the place is beyond the first page,
    /// - when the page differs from the own position,
    /// - with `final_save` (leaving the document), also when the place in the page moved by
    ///   at least [`READING_OFFSET_STEP`] or the view differs.
    ///
    /// Returns whether a line was written. A copy not taken over and a file that may be one
    /// of several documents get none (`Ok(false)`).
    ///
    /// Without `moved` the place is where the document opened, from the local
    /// `reading.json` of this device: then it is written only when leaving (`final_save`),
    /// for a document already known, and while no device has a reading position of it yet.
    /// So a place kept before positions were shared comes into the log once, without
    /// pushing a newer one of another device aside and without a companion folder.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading or writing fails, also for a library open
    /// read-only.
    pub fn set_reading(
        &self,
        handle: &DocumentHandle,
        place: ReadPlace,
        final_save: bool,
        moved: bool,
    ) -> Result<bool, MarkupError> {
        if matches!(
            handle.status(),
            DocumentStatus::Copy { .. } | DocumentStatus::Ambiguous { .. }
        ) {
            return Ok(false);
        }
        if !moved {
            let DocumentStatus::Document(doc) = handle.status() else {
                return Ok(false);
            };
            if !final_save || latest(&self.store.readpos(doc)?).is_some() {
                return Ok(false);
            }
        }
        let device = self.identity.id();
        let offset = written_offset(place.offset);
        let view = read_view(place.view);
        // Before registering: a file read only on its first page stays unknown.
        let known = match handle.status() {
            DocumentStatus::Document(doc) => self
                .store
                .object(&ObjectType::Readpos, ReadPos::id_for(doc, device))?
                .and_then(|state| ReadPos::of(&state)),
            _ => None,
        };
        let page = place.page.saturating_add(1);
        let wanted = match &known {
            None => place.page > 0,
            Some(own) if own.page != page => true,
            Some(own) => {
                final_save
                    && ((own.offset - offset).abs() >= f64::from(READING_OFFSET_STEP) - 1e-9
                        || own.view != view)
            }
        };
        if !wanted {
            return Ok(false);
        }
        let doc = self.document_for_writing(handle)?;
        // Registering may have taken a new device id.
        let device = self.identity.id();
        let position = ReadPos {
            page,
            offset,
            view,
            extra: Map::new(),
        };
        position
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        self.store.write(Change {
            op: Op::Put,
            t: ObjectType::Readpos,
            id: ReadPos::id_for(doc, device),
            doc: Some(doc),
            base: None,
            data: Some(to_map(&position)?),
        })?;
        Ok(true)
    }

    /// The latest reading position of the document of `handle` over all devices; `None`
    /// for a file that is no document and for a document without one. Never writes.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn reading_news(
        &self,
        handle: &DocumentHandle,
    ) -> Result<Option<ReadingNews>, MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(None);
        };
        let states = self.store.readpos(doc)?;
        let Some(state) = latest(&states) else {
            return Ok(None);
        };
        let (Some(position), Some(time)) = (ReadPos::of(state), state.field_time(READPOS_PAGE))
        else {
            return Ok(None);
        };
        #[allow(
            clippy::cast_possible_truncation,
            reason = "an offset within 0 to 1 fits f32"
        )]
        let offset = position.offset as f32;
        Ok(Some(ReadingNews {
            page: position.page.saturating_sub(1),
            offset,
            view: reading_view(&position.view),
            device: time.device,
            own: time.device == self.identity.id(),
            platform: self.platform_of(time.device),
            time_ms: time.millis,
        }))
    }

    /// Platform from `devices/<device>.json`, without asking for a download.
    fn platform_of(&self, device: DeviceId) -> Option<String> {
        let bytes = self.files.read_from(&device_entry_path(device), 0).ok()?;
        DeviceEntry::parse(&bytes).map(|entry| entry.platform)
    }
}

//! Page sizes the engine returned, by document and page. Lives only in the worker thread,
//! so a tile does not cost an extra page access for its grid.

use std::collections::HashMap;

use super::WorkerDocument;
use crate::types::PageSize;

#[derive(Default)]
pub(crate) struct PageSizes {
    sizes: HashMap<(WorkerDocument, u32), PageSize>,
}

impl PageSizes {
    /// The kept size of the page, otherwise the answer of `ask`. Only a successful answer
    /// is kept, after an error `ask` runs again next time.
    pub(crate) fn get_or_ask<E>(
        &mut self,
        doc: WorkerDocument,
        page: u32,
        ask: impl FnOnce() -> Result<PageSize, E>,
    ) -> Result<PageSize, E> {
        if let Some(&size) = self.sizes.get(&(doc, page)) {
            return Ok(size);
        }
        let size = ask()?;
        self.sizes.insert((doc, page), size);
        Ok(size)
    }

    /// Forgets the sizes of a closed document.
    pub(crate) fn close_document(&mut self, doc: WorkerDocument) {
        self.sizes.retain(|&(d, _), _| d != doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PageSize = PageSize {
        width: 612.0,
        height: 792.0,
    };

    #[test]
    fn asks_once_per_page_and_again_after_an_error() {
        let mut sizes = PageSizes::default();
        let mut asked = 0;
        for _ in 0..3 {
            let size = sizes.get_or_ask(WorkerDocument(1), 0, || {
                asked += 1;
                Ok::<_, ()>(SIZE)
            });
            assert_eq!(size, Ok(SIZE));
        }
        assert_eq!(asked, 1);

        for _ in 0..2 {
            let size = sizes.get_or_ask(WorkerDocument(1), 1, || {
                asked += 1;
                Err(())
            });
            assert_eq!(size, Err(()));
        }
        assert_eq!(asked, 3, "an error is not kept");
    }

    #[test]
    fn close_document_forgets_only_its_sizes() {
        let mut sizes = PageSizes::default();
        for doc in [1, 2] {
            for page in 0..2 {
                let _ = sizes.get_or_ask(WorkerDocument(doc), page, || Ok::<_, ()>(SIZE));
            }
        }
        sizes.close_document(WorkerDocument(1));
        assert_eq!(sizes.sizes.len(), 2);
        assert!(sizes.sizes.keys().all(|&(d, _)| d == WorkerDocument(2)));
    }
}

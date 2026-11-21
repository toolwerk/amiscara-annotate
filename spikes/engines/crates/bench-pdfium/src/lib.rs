//! Gemeinsame Bindung an libpdfium (dynamisch, Pfad aus `PDFIUM_LIB_DIR`).

use pdfium_render::prelude::*;
use std::sync::OnceLock;

pub fn pdfium() -> &'static Pdfium {
    static P: OnceLock<Pdfium> = OnceLock::new();
    P.get_or_init(|| {
        let dir = std::env::var("PDFIUM_LIB_DIR")
            .unwrap_or_else(|_| "vendor/pdfium-mac-arm64/lib".into());
        let b = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&dir))
            .expect("libpdfium laden (PDFIUM_LIB_DIR setzen)");
        Pdfium::new(b)
    })
}

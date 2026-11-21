//! Entry point of the UniFFI binding generator, used by `scripts/build-ffi.sh`.

fn main() {
    uniffi::uniffi_bindgen_main();
}

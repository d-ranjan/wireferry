//! `cargo run -p uniffi-bindgen -- generate --library <libantarshare_android.so>
//! --language kotlin --out-dir <dir>`: the same uniffi version as the bridge.

fn main() {
    uniffi::uniffi_bindgen_main()
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    papermoth_app::launch::main()
}

#[cfg(target_arch = "wasm32")]
fn main() {}

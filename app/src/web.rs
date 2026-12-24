//! Starting inside a page of a browser.

use crate::app::App;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use wasm_bindgen::prelude::*;

/// Something was changed and not saved.
static DIRTY: AtomicBool = AtomicBool::new(false);

/// Called by the page with the surface to draw on.
#[wasm_bindgen]
pub async fn start(canvas: web_sys::HtmlCanvasElement) -> Result<(), JsValue> {
    if let Some(w) = web_sys::window() {
        // The browser asks whether to leave while there is unsaved work.
        let ask = Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(|e: web_sys::BeforeUnloadEvent| {
            if DIRTY.load(Relaxed) {
                e.prevent_default();
                e.set_return_value("There are changes that were not saved.");
            }
        });
        w.set_onbeforeunload(Some(ask.as_ref().unchecked_ref()));
        ask.forget();
    }
    // Signs that the built-in fonts do not have, such as ☐ and ✓, come from those of the window.
    papermoth_core::fonts::set_library(egui::FontDefinitions::default().font_data.values().map(|f| (*f.font).as_ref().to_vec()).collect());
    eframe::WebRunner::new().start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx))))).await
}

/// Name the tab of the browser.
pub fn title(t: &str) {
    if let Some(d) = web_sys::window().and_then(|w| w.document()) {
        d.set_title(t);
    }
}

pub fn frame(app: &App) {
    DIRTY.store(app.tabs.iter().any(|t| t.is_dirty()), Relaxed);
}

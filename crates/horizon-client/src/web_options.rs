//! Runtime launch configuration for web/wasm targets.
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

pub static PLAYER_NAME: RwLock<Option<String>> = RwLock::new(None);
pub static WORLD_NAME: RwLock<Option<String>> = RwLock::new(None);
pub static RENDER_DISTANCE: RwLock<Option<u32>> = RwLock::new(None);
pub static CREATIVE: AtomicBool = AtomicBool::new(false);
static SAVE_REQUESTED: AtomicBool = AtomicBool::new(false);
static PAUSE_REQUESTED: AtomicBool = AtomicBool::new(false);
static WEB_MOUSE_DELTA: std::sync::Mutex<(f64, f64)> = std::sync::Mutex::new((0.0, 0.0));

pub fn request_web_save() {
    SAVE_REQUESTED.store(true, Ordering::Relaxed);
}

pub fn take_web_save_request() -> bool {
    SAVE_REQUESTED.swap(false, Ordering::Relaxed)
}

pub fn request_web_pause() {
    PAUSE_REQUESTED.store(true, Ordering::Relaxed);
}

pub fn take_web_pause_request() -> bool {
    PAUSE_REQUESTED.swap(false, Ordering::Relaxed)
}

#[cfg(target_arch = "wasm32")]
pub fn notify_web_quit() {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onQuit)]
        fn clouds_on_quit();
    }
    clouds_on_quit();
}

pub fn push_web_mouse_motion(dx: f64, dy: f64) {
    if dx.is_finite() && dy.is_finite()
        && let Ok(mut lock) = WEB_MOUSE_DELTA.lock()
    {
        lock.0 += dx;
        lock.1 += dy;
    }
}

pub fn take_web_mouse_motion() -> (f64, f64) {
    if let Ok(mut lock) = WEB_MOUSE_DELTA.lock() {
        std::mem::take(&mut *lock)
    } else {
        (0.0, 0.0)
    }
}

pub fn set_options(name: Option<String>, world: Option<String>, dist: Option<u32>, creative: bool) {
    if let Ok(mut lock) = PLAYER_NAME.write() {
        *lock = name;
    }
    if let Ok(mut lock) = WORLD_NAME.write() {
        *lock = world;
    }
    if let Ok(mut lock) = RENDER_DISTANCE.write() {
        *lock = dist;
    }
    CREATIVE.store(creative, Ordering::Relaxed);
}

#[cfg(target_arch = "wasm32")]
pub fn is_web_pointer_locked() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.pointer_lock_element())
        .is_some()
}

#[cfg(target_arch = "wasm32")]
pub fn request_web_pointer_lock() {
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && doc.pointer_lock_element().is_none()
        && let Some(canvas) = doc.get_element_by_id("clouds-canvas")
    {
        canvas.request_pointer_lock();
    }
}

#[cfg(target_arch = "wasm32")]
pub fn exit_web_pointer_lock() {
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && doc.pointer_lock_element().is_some()
    {
        doc.exit_pointer_lock();
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn is_web_pointer_locked() -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub fn request_web_pointer_lock() {}

#[cfg(not(target_arch = "wasm32"))]
pub fn exit_web_pointer_lock() {}

//! Runtime launch configuration for web/wasm targets.
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

pub static PLAYER_NAME: RwLock<Option<String>> = RwLock::new(None);
pub static WORLD_NAME: RwLock<Option<String>> = RwLock::new(None);
pub static RENDER_DISTANCE: RwLock<Option<u32>> = RwLock::new(None);
pub static CREATIVE: AtomicBool = AtomicBool::new(false);
static SAVE_REQUESTED: AtomicBool = AtomicBool::new(false);
static PAUSE_REQUESTED: AtomicBool = AtomicBool::new(false);
static OPTIONS_DIRTY: AtomicBool = AtomicBool::new(false);
static WEB_SKIN_DIRTY: AtomicBool = AtomicBool::new(false);
static RELOAD_OPTIONS_TXT: AtomicBool = AtomicBool::new(false);
static RESOURCE_PACKS_DIRTY: AtomicBool = AtomicBool::new(false);
static TOUCH_ACTIVE: AtomicBool = AtomicBool::new(false);
static WEB_MOUSE_DELTA: std::sync::Mutex<(f64, f64)> = std::sync::Mutex::new((0.0, 0.0));
static WEB_TOUCH_ACTIONS: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());

pub enum WebTextEvent {
    Commit(String),
    Key(String),
}

static WEB_TEXT_EVENTS: std::sync::Mutex<Vec<WebTextEvent>> = std::sync::Mutex::new(Vec::new());

pub fn push_web_text_commit(text: String) {
    if !text.is_empty()
        && let Ok(mut queue) = WEB_TEXT_EVENTS.lock()
    {
        queue.push(WebTextEvent::Commit(text));
    }
}

pub fn push_web_text_key(key: String) {
    if !key.is_empty()
        && let Ok(mut queue) = WEB_TEXT_EVENTS.lock()
    {
        queue.push(WebTextEvent::Key(key));
    }
}

pub fn take_web_text_events() -> Vec<WebTextEvent> {
    WEB_TEXT_EVENTS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

pub fn push_web_touch_action(mapping: String, down: bool) {
    if let Ok(mut queue) = WEB_TOUCH_ACTIONS.lock() {
        queue.push((mapping, down));
    }
}

pub fn take_web_touch_actions() -> Vec<(String, bool)> {
    WEB_TOUCH_ACTIONS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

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

pub fn request_web_resource_packs_refresh() {
    RESOURCE_PACKS_DIRTY.store(true, Ordering::Relaxed);
}

pub fn take_web_resource_packs_refresh() -> bool {
    RESOURCE_PACKS_DIRTY.swap(false, Ordering::Relaxed)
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

#[cfg(target_arch = "wasm32")]
pub fn notify_web_save_complete() {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onSaveComplete)]
        fn clouds_on_save_complete();
    }
    clouds_on_save_complete();
}

#[cfg(target_arch = "wasm32")]
pub fn notify_web_screen_state(in_world: bool) {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onScreenState)]
        fn clouds_on_screen_state(in_world: bool);
    }
    clouds_on_screen_state(in_world);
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

pub fn set_player_name(name: String) {
    if let Ok(mut lock) = PLAYER_NAME.write() {
        *lock = Some(name);
    }
    OPTIONS_DIRTY.store(true, Ordering::Relaxed);
}

pub fn update_options(name: Option<String>, dist: Option<u32>, creative: Option<bool>) {
    if let Some(n) = name
        && let Ok(mut lock) = PLAYER_NAME.write()
    {
        *lock = Some(n);
    }
    if let Some(d) = dist
        && let Ok(mut lock) = RENDER_DISTANCE.write()
    {
        *lock = Some(d);
    }
    if let Some(c) = creative {
        CREATIVE.store(c, Ordering::Relaxed);
    }
    OPTIONS_DIRTY.store(true, Ordering::Relaxed);
}

pub fn take_web_options_dirty() -> bool {
    OPTIONS_DIRTY.swap(false, Ordering::Relaxed)
}

pub fn request_web_skin_update() {
    WEB_SKIN_DIRTY.store(true, Ordering::Relaxed);
}

pub fn take_web_skin_update() -> bool {
    WEB_SKIN_DIRTY.swap(false, Ordering::Relaxed)
}

pub fn request_web_options_reload() {
    RELOAD_OPTIONS_TXT.store(true, Ordering::Relaxed);
}

pub fn take_web_options_reload() -> bool {
    RELOAD_OPTIONS_TXT.swap(false, Ordering::Relaxed)
}

pub fn set_web_touch_active(active: bool) {
    TOUCH_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn is_web_touch_active() -> bool {
    TOUCH_ACTIVE.load(Ordering::Relaxed)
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
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = requestLock)]
        fn clouds_request_lock();
    }
    clouds_request_lock();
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

#[cfg(target_arch = "wasm32")]
pub fn notify_web_keybinds(json: &str) {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onKeybinds)]
        fn clouds_on_keybinds(json: &str);
    }
    clouds_on_keybinds(json);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn notify_web_keybinds(_json: &str) {}

#[cfg(target_arch = "wasm32")]
pub fn notify_web_text_input(active: bool) {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = setTextInputActive)]
        fn clouds_set_text_input_active(active: bool);
    }
    clouds_set_text_input_active(active);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn notify_web_text_input(_active: bool) {}

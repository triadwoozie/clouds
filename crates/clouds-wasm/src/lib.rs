//! WebAssembly entry point for Clouds (WebGPU Minecraft Java Edition client in browser).

use wasm_bindgen::prelude::*;
use std::sync::Arc;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn log(s: &str);
    #[wasm_bindgen(js_namespace = console)]
    fn warn(s: &str);
    #[wasm_bindgen(js_namespace = console)]
    fn error(s: &str);

    #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onLog)]
    fn clouds_on_log(level: &str, msg: &str);
    #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = onError)]
    fn clouds_on_error(msg: &str);
}

struct ConsoleLogger;
impl log::Log for ConsoleLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let msg = format!("[{}] {}", record.level(), record.args());
            match record.level() {
                log::Level::Error => {
                    error(&msg);
                    clouds_on_log("error", &msg);
                }
                log::Level::Warn => {
                    warn(&msg);
                    clouds_on_log("warn", &msg);
                }
                _ => {
                    log(&msg);
                    clouds_on_log("info", &msg);
                }
            }
        }
    }
    fn flush(&self) {}
}
static LOGGER: ConsoleLogger = ConsoleLogger;

/// High-resolution monotonic timer provider used by standard library Instant and SystemTime.
#[unsafe(no_mangle)]
pub extern "C" fn __clouds_now_ms() -> f64 {
    if let Some(win) = web_sys::window() {
        if let Some(perf) = win.performance() {
            return perf.now();
        }
    }
    js_sys::Date::now()
}

/// Standard library filesystem provider bridging std::fs into VFS & PreparedFiles.
#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_read(path_ptr: *const u8, path_len: usize, out_len: *mut usize) -> *mut u8 {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let path_str = match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };
    let path = std::path::Path::new(path_str);
    let clean_str = path_str.trim_start_matches('.').trim_start_matches('/');
    let clean = std::path::Path::new(clean_str);

    let bytes = horizon_core::prepared_files::read(clean)
        .or_else(|_| horizon_core::prepared_files::read(path));

    if let Ok(bytes) = bytes {
        let len = bytes.len();
        let mut b = bytes.into_boxed_slice();
        let ptr = b.as_mut_ptr();
        unsafe { *out_len = len; }
        std::mem::forget(b);
        ptr
    } else {
        std::ptr::null_mut()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_write(
    path_ptr: *const u8,
    path_len: usize,
    data_ptr: *const u8,
    data_len: usize,
) {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let path_str = match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => return,
    };
    let data_slice = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
    horizon_core::prepared_files::vfs_write(path_str, data_slice.to_vec());
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_remove_file(path_ptr: *const u8, path_len: usize) -> bool {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let Ok(path_str) = std::str::from_utf8(slice) else {
        return false;
    };
    horizon_core::prepared_files::vfs_remove(path_str)
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_remove_dir_all(path_ptr: *const u8, path_len: usize) -> usize {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let Ok(path_str) = std::str::from_utf8(slice) else {
        return 0;
    };
    horizon_core::prepared_files::vfs_remove_dir_all(path_str)
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_rename(
    from_ptr: *const u8,
    from_len: usize,
    to_ptr: *const u8,
    to_len: usize,
) -> bool {
    let from_slice = unsafe { std::slice::from_raw_parts(from_ptr, from_len) };
    let to_slice = unsafe { std::slice::from_raw_parts(to_ptr, to_len) };
    let (Ok(from_str), Ok(to_str)) = (std::str::from_utf8(from_slice), std::str::from_utf8(to_slice)) else {
        return false;
    };
    horizon_core::prepared_files::vfs_rename(from_str, to_str)
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_readdir(path_ptr: *const u8, path_len: usize, out_len: *mut usize) -> *mut u8 {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let path_str = match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };
    let path = std::path::Path::new(path_str);
    let mut entries = horizon_core::prepared_files::list_dir(path);
    if entries.is_empty() {
        let clean = path_str.trim_start_matches('.').trim_start_matches('/');
        entries = horizon_core::prepared_files::list_dir(std::path::Path::new(clean));
    }
    if entries.is_empty() {
        unsafe { *out_len = 0; }
        return std::ptr::null_mut();
    }
    let mut payload = Vec::new();
    for entry in entries {
        payload.extend_from_slice(entry.as_bytes());
        payload.push(0);
    }
    let len = payload.len();
    let mut b = payload.into_boxed_slice();
    let ptr = b.as_mut_ptr();
    unsafe { *out_len = len; }
    std::mem::forget(b);
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_stat(
    path_ptr: *const u8,
    path_len: usize,
    out_size: *mut u64,
    out_is_dir: *mut bool,
) -> bool {
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
    let path_str = match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let path = std::path::Path::new(path_str);
    let clean_str = path_str.trim_start_matches('.').trim_start_matches('/');
    let clean_path = std::path::Path::new(clean_str);

    if let Ok(bytes) = horizon_core::prepared_files::read(path) {
        unsafe {
            *out_size = bytes.len() as u64;
            *out_is_dir = false;
        }
        return true;
    }
    if let Ok(bytes) = horizon_core::prepared_files::read(clean_path) {
        unsafe {
            *out_size = bytes.len() as u64;
            *out_is_dir = false;
        }
        return true;
    }

    let entries = horizon_core::prepared_files::list_dir(path);
    if !entries.is_empty() {
        unsafe {
            *out_size = 0;
            *out_is_dir = true;
        }
        return true;
    }
    let entries_clean = horizon_core::prepared_files::list_dir(clean_path);
    if !entries_clean.is_empty() {
        unsafe {
            *out_size = 0;
            *out_is_dir = true;
        }
        return true;
    }

    if clean_str.is_empty() || path_str == "." {
        unsafe {
            *out_size = 0;
            *out_is_dir = true;
        }
        return true;
    }

    false
}

#[unsafe(no_mangle)]
pub extern "C" fn __clouds_fs_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        unsafe {
            let _ = Box::from_raw(std::slice::from_raw_parts_mut(ptr, len));
        }
    }
}

/// Store a file in the virtual filesystem.
/// If `path == "horizon-data.bin"`, automatically loads it into `PreparedFiles`.
#[wasm_bindgen]
pub fn clouds_vfs_write(path: String, data: Vec<u8>) -> Result<(), JsValue> {
    if path == "horizon-data.bin" || path.ends_with("/horizon-data.bin") {
        let bytes: Arc<[u8]> = Arc::from(data.clone());
        match horizon_core::prepared_files::PreparedFiles::from_bytes(bytes) {
            Ok(Some(files)) => {
                horizon_core::prepared_files::set_global_prepared(Arc::new(files));
                log("[Clouds] Loaded horizon-data.bin container into memory.");
            }
            Ok(None) => {
                error("[Clouds] horizon-data.bin header or version invalid.");
            }
            Err(e) => {
                error(&format!("[Clouds] Failed to parse horizon-data.bin: {e}"));
            }
        }
    }
    let clean = path.trim_start_matches('.').trim_start_matches('/').to_string();
    horizon_core::prepared_files::vfs_write_clean(&clean, data);
    Ok(())
}

/// Read a file from the virtual filesystem by exact normalized path.
#[wasm_bindgen]
pub fn clouds_vfs_read(path: String) -> Option<Vec<u8>> {
    horizon_core::prepared_files::vfs_read_exact(&path)
}

/// Drain and return all VFS file paths modified, created, renamed, or deleted since the last call.
#[wasm_bindgen]
pub fn clouds_vfs_take_dirty() -> Vec<String> {
    horizon_core::prepared_files::vfs_take_dirty()
}

/// Return JSON array `[{"name":..., "files":...}]` of saved worlds directly from Rust VFS.
#[wasm_bindgen]
pub fn clouds_list_saves() -> String {
    let saves = horizon_core::prepared_files::vfs_list_saves();
    let entries: Vec<String> = saves
        .into_iter()
        .map(|(name, files)| {
            let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
            format!("{{\"name\":\"{escaped}\",\"files\":{files}}}")
        })
        .collect();
    format!("[{}]", entries.join(","))
}

/// List all normalized VFS file paths under `prefix` (e.g. `saves/New World/`).
#[wasm_bindgen]
pub fn clouds_vfs_list_prefix(prefix: String) -> Vec<String> {
    horizon_core::prepared_files::vfs_list_prefix(&prefix)
}

/// Remove a world folder from Rust's in-memory VFS.
#[wasm_bindgen]
pub fn clouds_vfs_delete_world(name: String) {
    let clean = name.trim_matches('/');
    if !clean.is_empty() {
        horizon_core::prepared_files::vfs_remove_dir_all(&format!("saves/{clean}"));
    }
}

/// Forward browser pointer-lock or touch-drag look deltas to the engine.
#[wasm_bindgen]
pub fn clouds_on_mouse_motion(dx: f64, dy: f64) {
    horizon_client::web_options::push_web_mouse_motion(dx, dy);
}

/// Inform the engine whether mobile touch controls are active (bypasses pointer lock).
#[wasm_bindgen]
pub fn clouds_set_touch_active(active: bool) {
    horizon_client::web_options::set_web_touch_active(active);
}

/// Queue a touch button/joystick input by Minecraft keybind mapping name (e.g. `key.sneak`, `key.togglePerspective`).
#[wasm_bindgen]
pub fn clouds_set_touch_action(mapping: String, down: bool) {
    horizon_client::web_options::push_web_touch_action(mapping, down);
}

/// Queue committed text from the mobile virtual keyboard bridge.
#[wasm_bindgen]
pub fn clouds_text_input(text: String) {
    horizon_client::web_options::push_web_text_commit(text);
}

/// Queue a control key (`Backspace`, `Enter`, `Escape`) from the mobile virtual keyboard bridge.
#[wasm_bindgen]
pub fn clouds_text_key(key: String) {
    horizon_client::web_options::push_web_text_key(key);
}

/// Request an immediate world save + flush on the next engine frame.
#[wasm_bindgen]
pub fn clouds_request_save() {
    horizon_client::web_options::request_web_save();
}

/// Request the game to open the pause menu (used on browser pointerlock exit via ESC).
#[wasm_bindgen]
pub fn clouds_request_pause() {
    horizon_client::web_options::request_web_pause();
}

/// Update the active offline player username in Rust before world entry.
#[wasm_bindgen]
pub fn clouds_set_player_name(name: String) {
    horizon_client::web_options::set_player_name(name);
}

/// Apply a browser-selected offline skin to the local player.
#[wasm_bindgen]
pub fn clouds_set_player_skin(
    kind: String,
    png: Option<Vec<u8>>,
    slim: bool,
) -> Result<(), JsValue> {
    horizon_client_render::skins::set_web_offline_skin_override(&kind, png, slim).map_err(|e| {
        error(&format!("[Clouds Skin] Failed to apply skin ({kind}): {e}"));
        JsValue::from_str(&e)
    })?;
    horizon_client::web_options::request_web_skin_update();
    Ok(())
}

/// Write `options.txt` into Rust VFS and ask the running engine to reload/apply it.
#[wasm_bindgen]
pub fn clouds_reload_options(options_txt: String) {
    horizon_core::prepared_files::vfs_write_clean("options.txt", options_txt.into_bytes());
    horizon_client::web_options::request_web_options_reload();
}

/// Live-update web options (username, render distance, creative mode) from the HTML UI.
#[wasm_bindgen]
pub fn clouds_update_options(
    username: Option<String>,
    render_distance: Option<u32>,
    creative: Option<bool>,
) {
    horizon_client::web_options::update_options(username, render_distance, creative);
}

/// Start the Clouds game engine inside the browser.
#[wasm_bindgen]
pub async fn clouds_start(
    username: Option<String>,
    world_name: Option<String>,
    render_distance: Option<u32>,
    creative: Option<bool>,
) -> Result<(), JsValue> {
    // Install panic hook FIRST so any early errors or asserts are reported
    std::panic::set_hook(Box::new(|info| {
        let location = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Box<Any>".to_string()
        };
        let msg = format!("[Clouds Engine Panic] {payload}{location}");
        error(&msg);
        clouds_on_error(&msg);
    }));

    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);

    log("[Clouds] Requesting browser WebGPU adapter and device...");
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::BROWSER_WEBGPU;
    let instance = wgpu::Instance::new(descriptor);

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        })
        .await
        .map_err(|e| JsValue::from_str(&format!("Browser WebGPU requestAdapter failed: {e}")))?;

    let limits = adapter.limits();
    let features = adapter.features()
        & (wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::SUBGROUP
            | wgpu::Features::TEXTURE_ATOMIC
            | wgpu::Features::CLEAR_TEXTURE);

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("Clouds WebGPU Device"),
            required_features: features,
            required_limits: limits,
            ..Default::default()
        })
        .await
        .map_err(|e| JsValue::from_str(&format!("Browser WebGPU requestDevice failed: {e}")))?;

    horizon_client_render::gfx::set_preloaded_gpu(instance, adapter, device, queue);
    log("[Clouds] WebGPU adapter and device preloaded successfully.");

    let name = username.unwrap_or_else(|| "Clouds".to_string());
    horizon_client::ws_net::set_transport_hooks(
        |id, url| clouds_ws_connect(id, url),
        |id, data| clouds_ws_send(id, data),
        |id| clouds_ws_close(id),
    );
    horizon_client::web_options::set_options(
        Some(name),
        world_name,
        render_distance,
        creative.unwrap_or(false),
    );

    log("[Clouds] Initializing Clouds game client...");

    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        horizon_client::entry::main();
    }));

    if let Err(e) = res {
        let desc = if let Some(s) = e.downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = e.downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown panic".to_string()
        };
        error(&format!("[Clouds Engine Error] {desc}"));
        return Err(JsValue::from_str(&format!("Clouds engine panic: {desc}")));
    }

    Ok(())
}

/// Notify Rust that a browser WebSocket connection opened.
#[wasm_bindgen]
pub fn clouds_ws_on_open(id: u32) {
    horizon_client::ws_net::push_ws_open(id);
}

/// Forward binary WebSocket data from the browser to Rust.
#[wasm_bindgen]
pub fn clouds_ws_on_message(id: u32, data: Vec<u8>) {
    horizon_client::ws_net::push_ws_message(id, data);
}

/// Notify Rust that a browser WebSocket connection errored.
#[wasm_bindgen]
pub fn clouds_ws_on_error(id: u32, message: String) {
    horizon_client::ws_net::push_ws_error(id, message);
}

/// Notify Rust that a browser WebSocket connection closed.
#[wasm_bindgen]
pub fn clouds_ws_on_close(id: u32, reason: String) {
    horizon_client::ws_net::push_ws_close(id, reason);
}

/// Request that the game refresh its Resource Packs list from the VFS `resourcepacks/` folder.
#[wasm_bindgen]
pub fn clouds_refresh_resource_packs() {
    horizon_client::web_options::request_web_resource_packs_refresh();
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = wsConnect)]
    fn clouds_ws_connect(id: u32, url: &str);
    #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = wsSend)]
    fn clouds_ws_send(id: u32, data: &[u8]);
    #[wasm_bindgen(js_namespace = ["window", "CloudsWeb"], js_name = wsClose)]
    fn clouds_ws_close(id: u32);
}

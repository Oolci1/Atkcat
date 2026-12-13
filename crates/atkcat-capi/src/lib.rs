//! C-ABI bindings (`atkcat-capi`) for embedding Atkcat in Windows and Linux host browsers.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::ptr;

use atkcat_core::{
    Engine, EngineConfig, KeyEvent, MouseButton, MouseEvent, MouseEventKind, ViewId, WheelEvent,
};
use atkcat_platform::NativeWindowHandle;

#[repr(C)]
pub struct AtkcatEngine {
    inner: Engine,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtkcatStatus {
    Ok = 0,
    InvalidArgument = 1,
    ViewNotFound = 2,
    NetworkError = 3,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtkcatWindowKind {
    Headless = 0,
    Win32 = 1,
    X11 = 2,
    Wayland = 3,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AtkcatWindowHandle {
    pub kind: AtkcatWindowKind,
    pub handle_a: usize,
    pub handle_b: u64,
}

impl From<AtkcatWindowHandle> for NativeWindowHandle {
    fn from(h: AtkcatWindowHandle) -> Self {
        match h.kind {
            AtkcatWindowKind::Headless => NativeWindowHandle::Headless,
            AtkcatWindowKind::Win32 => NativeWindowHandle::Win32 { hwnd: h.handle_a },
            AtkcatWindowKind::X11 => NativeWindowHandle::X11 {
                display: h.handle_a,
                window: h.handle_b,
            },
            AtkcatWindowKind::Wayland => NativeWindowHandle::Wayland {
                display: h.handle_a,
                surface: h.handle_b as usize,
            },
        }
    }
}

#[no_mangle]
pub extern "C" fn atkcat_engine_create(user_agent: *const c_char) -> *mut AtkcatEngine {
    let ua = if user_agent.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(user_agent) }
            .to_str()
            .ok()
            .map(|s| s.to_string())
    };
    let engine = Engine::init(EngineConfig { user_agent: ua });
    Box::into_raw(Box::new(AtkcatEngine { inner: engine }))
}

/// # Safety
/// `engine` must be a valid pointer returned by `atkcat_engine_create` or null.
#[no_mangle]
pub unsafe extern "C" fn atkcat_engine_destroy(engine: *mut AtkcatEngine) {
    if !engine.is_null() {
        unsafe {
            drop(Box::from_raw(engine));
        }
    }
}

/// # Safety
/// `engine` and `out_view_id` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_create(
    engine: *mut AtkcatEngine,
    width: u32,
    height: u32,
    window: AtkcatWindowHandle,
    out_view_id: *mut u64,
) -> AtkcatStatus {
    if engine.is_null() || out_view_id.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.create_view(width, height, window.into()) {
        Ok(id) => {
            unsafe { *out_view_id = id };
            AtkcatStatus::Ok
        }
        Err(_) => AtkcatStatus::InvalidArgument,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_destroy(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.destroy_view(view_id) {
        Ok(()) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_resize(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    width: u32,
    height: u32,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.resize(view_id, width, height) {
        Ok(()) => AtkcatStatus::Ok,
        Err(atkcat_core::EngineError::InvalidDimensions) => AtkcatStatus::InvalidArgument,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` and `url` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_navigate(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    url: *const c_char,
) -> AtkcatStatus {
    if engine.is_null() || url.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let Ok(url_str) = unsafe { CStr::from_ptr(url) }.to_str() else {
        return AtkcatStatus::InvalidArgument;
    };
    let eng = unsafe { &mut (*engine).inner };
    match eng.navigate(view_id, url_str) {
        Ok(()) => AtkcatStatus::Ok,
        Err(atkcat_core::EngineError::ViewNotFound(_)) => AtkcatStatus::ViewNotFound,
        Err(_) => AtkcatStatus::NetworkError,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_reload(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.reload(view_id) {
        Ok(()) => AtkcatStatus::Ok,
        Err(atkcat_core::EngineError::ViewNotFound(_)) => AtkcatStatus::ViewNotFound,
        Err(_) => AtkcatStatus::NetworkError,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_stop(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.stop(view_id) {
        Ok(()) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer. Returned string must be freed with `atkcat_string_free`.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_get_title(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
) -> *mut c_char {
    if engine.is_null() {
        return ptr::null_mut();
    }
    let eng = unsafe { &(*engine).inner };
    let Ok(view) = eng.view(view_id) else {
        return ptr::null_mut();
    };
    CString::new(view.title.as_str())
        .map(|s| s.into_raw())
        .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `engine` must be a valid pointer. Returned string must be freed with `atkcat_string_free`.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_get_url(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
) -> *mut c_char {
    if engine.is_null() {
        return ptr::null_mut();
    }
    let eng = unsafe { &(*engine).inner };
    let Ok(view) = eng.view(view_id) else {
        return ptr::null_mut();
    };
    let url_str = view
        .current_url
        .as_ref()
        .map(|u| u.to_string())
        .unwrap_or_default();
    CString::new(url_str)
        .map(|s| s.into_raw())
        .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `engine` must be a valid pointer. If a link or form was activated, `out_url` receives a
/// newly allocated string that must be freed with `atkcat_string_free`.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_click(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    x: f32,
    y: f32,
    out_url: *mut *mut c_char,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    if !out_url.is_null() {
        unsafe { *out_url = ptr::null_mut() };
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.click(view_id, x, y) {
        Ok(Some(url)) => {
            if !out_url.is_null() {
                if let Ok(cs) = CString::new(url) {
                    unsafe { *out_url = cs.into_raw() };
                }
            }
            AtkcatStatus::Ok
        }
        Ok(None) => AtkcatStatus::Ok,
        Err(atkcat_core::EngineError::ViewNotFound(_)) => AtkcatStatus::ViewNotFound,
        Err(_) => AtkcatStatus::NetworkError,
    }
}

/// # Safety
/// `engine` and `out_cursor` must be valid non-null pointers.
/// `out_cursor`: `0` = arrow, `1` = hand/pointer, `2` = text I-beam.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_cursor_at(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    x: f32,
    y: f32,
    out_cursor: *mut u8,
) -> AtkcatStatus {
    if engine.is_null() || out_cursor.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &(*engine).inner };
    match eng.cursor_at(view_id, x, y) {
        Ok(c) => {
            unsafe { *out_cursor = c };
            AtkcatStatus::Ok
        }
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer. `text` may be null or a valid UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_dispatch_key_text(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    key_code: u32,
    text: *const c_char,
    pressed: bool,
    out_url: *mut *mut c_char,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    if !out_url.is_null() {
        unsafe { *out_url = ptr::null_mut() };
    }
    let text_opt = if text.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(text) }
            .to_str()
            .ok()
            .map(|s| s.to_string())
    };
    let eng = unsafe { &mut (*engine).inner };
    match eng.dispatch_key_and_submit(
        view_id,
        KeyEvent {
            key_code,
            text: text_opt,
            pressed,
        },
    ) {
        Ok(Some(url)) => {
            if !out_url.is_null() {
                if let Ok(cs) = CString::new(url) {
                    unsafe { *out_url = cs.into_raw() };
                }
            }
            AtkcatStatus::Ok
        }
        Ok(None) => AtkcatStatus::Ok,
        Err(atkcat_core::EngineError::ViewNotFound(_)) => AtkcatStatus::ViewNotFound,
        Err(_) => AtkcatStatus::NetworkError,
    }
}

/// # Safety
/// `s` must be a pointer returned by `atkcat_view_get_title`/`get_url`/`click` or null.
#[no_mangle]
pub unsafe extern "C" fn atkcat_string_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe {
            drop(CString::from_raw(s));
        }
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_dispatch_mouse(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    kind: u8,
    button: u8,
    x: f32,
    y: f32,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let ev = MouseEvent {
        kind: match kind {
            1 => MouseEventKind::Down,
            2 => MouseEventKind::Up,
            _ => MouseEventKind::Move,
        },
        button: match button {
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            _ => MouseButton::Left,
        },
        x,
        y,
    };
    let eng = unsafe { &mut (*engine).inner };
    match eng.dispatch_mouse(view_id, ev) {
        Ok(_) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_dispatch_wheel(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    delta_x: f32,
    delta_y: f32,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.dispatch_wheel(view_id, WheelEvent { delta_x, delta_y }) {
        Ok(()) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_dispatch_key(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    key_code: u32,
    pressed: bool,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.dispatch_key(
        view_id,
        KeyEvent {
            key_code,
            text: None,
            pressed,
        },
    ) {
        Ok(()) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_set_focus(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    focused: bool,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.set_focus(view_id, focused) {
        Ok(()) => AtkcatStatus::Ok,
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine` must be a valid pointer and `out_repainted` may be null.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_tick(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    out_repainted: *mut bool,
) -> AtkcatStatus {
    if engine.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.tick(view_id) {
        Ok(repainted) => {
            if !out_repainted.is_null() {
                unsafe {
                    *out_repainted = repainted;
                }
            }
            AtkcatStatus::Ok
        }
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

/// # Safety
/// `engine`, `out_pixels`, `out_width`, `out_height` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn atkcat_view_render(
    engine: *mut AtkcatEngine,
    view_id: ViewId,
    out_pixels: *mut *const u8,
    out_width: *mut u32,
    out_height: *mut u32,
) -> AtkcatStatus {
    if engine.is_null() || out_pixels.is_null() || out_width.is_null() || out_height.is_null() {
        return AtkcatStatus::InvalidArgument;
    }
    let eng = unsafe { &mut (*engine).inner };
    match eng.render(view_id) {
        Ok(fb) => {
            unsafe {
                *out_pixels = fb.pixels.as_ptr();
                *out_width = fb.width;
                *out_height = fb.height;
            }
            AtkcatStatus::Ok
        }
        Err(_) => AtkcatStatus::ViewNotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capi_lifecycle_and_render() {
        unsafe {
            let eng = atkcat_engine_create(ptr::null());
            assert!(!eng.is_null());

            let mut view_id = 0u64;
            let st = atkcat_view_create(
                eng,
                160,
                120,
                AtkcatWindowHandle {
                    kind: AtkcatWindowKind::Headless,
                    handle_a: 0,
                    handle_b: 0,
                },
                &mut view_id,
            );
            assert_eq!(st, AtkcatStatus::Ok);

            let url = CString::new("data:text/html,<title>CAPI</title><body style='margin:0;background:#10b981'>OK</body>").unwrap();
            assert_eq!(atkcat_view_navigate(eng, view_id, url.as_ptr()), AtkcatStatus::Ok);

            let title = atkcat_view_get_title(eng, view_id);
            assert!(!title.is_null());
            assert_eq!(CStr::from_ptr(title).to_str().unwrap(), "CAPI");
            atkcat_string_free(title);

            let mut px: *const u8 = ptr::null();
            let mut w = 0u32;
            let mut h = 0u32;
            assert_eq!(atkcat_view_render(eng, view_id, &mut px, &mut w, &mut h), AtkcatStatus::Ok);
            assert_eq!((w, h), (160, 120));
            assert!(!px.is_null());

            assert_eq!(atkcat_view_destroy(eng, view_id), AtkcatStatus::Ok);
            atkcat_engine_destroy(eng);
        }
    }
}

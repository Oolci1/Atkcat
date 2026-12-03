//! Cross-platform OS abstraction layer for Atkcat (Windows & Linux).
//!
//! Isolates windowing handles, surface targets, font discovery, clipboard,
//! filesystem paths, and system locale behind portable traits so the core
//! engine stays OS-agnostic.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "windows")]
pub mod win;

#[cfg(target_os = "linux")]
pub mod linux;

/// Native window handle passed by an embedder on Windows or Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeWindowHandle {
    /// Win32 HWND pointer.
    Win32 { hwnd: usize },
    /// X11 Window ID + Display pointer.
    X11 { display: usize, window: u64 },
    /// Wayland wl_surface + wl_display pointers.
    Wayland { display: usize, surface: usize },
    /// Headless / offscreen rendering target.
    Headless,
}

/// Pixel format expected by the host surface/swapchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8,
    Bgra8,
}

/// OS metadata reported by the active platform backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformInfo {
    pub os_name: &'static str,
    pub arch: &'static str,
    pub preferred_pixel_format: PixelFormat,
    pub default_sans_font: String,
    pub default_mono_font: String,
    pub user_agent_platform: &'static str,
}

/// Font descriptor discovered on the host system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFont {
    pub family: String,
    pub path: PathBuf,
}

/// Portable clipboard interface.
pub trait ClipboardBackend: Send + Sync {
    fn get_text(&self) -> Option<String>;
    fn set_text(&self, text: &str);
}

/// Portable system font discovery interface.
pub trait FontDiscovery: Send + Sync {
    fn system_font_dirs(&self) -> Vec<PathBuf>;
    fn discover_fonts(&self) -> Vec<SystemFont>;
}

/// Portable OS integration trait implemented for Windows and Linux.
pub trait PlatformBackend: Send + Sync {
    fn info(&self) -> PlatformInfo;
    fn cache_dir(&self) -> PathBuf;
    fn data_dir(&self) -> PathBuf;
    fn clipboard(&self) -> &dyn ClipboardBackend;
    fn fonts(&self) -> &dyn FontDiscovery;
}

/// In-memory clipboard fallback for headless/isolated contexts.
#[derive(Default)]
pub struct MemoryClipboard {
    content: Mutex<Option<String>>,
}

impl ClipboardBackend for MemoryClipboard {
    fn get_text(&self) -> Option<String> {
        self.content.lock().ok().and_then(|g| g.clone())
    }

    fn set_text(&self, text: &str) {
        if let Ok(mut g) = self.content.lock() {
            *g = Some(text.to_string());
        }
    }
}

/// Returns the default platform backend for the current compilation target.
pub fn default_platform() -> Arc<dyn PlatformBackend> {
    #[cfg(target_os = "windows")]
    {
        Arc::new(win::WindowsPlatform::new())
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxPlatform::new())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        compile_error!("Atkcat currently supports Windows and Linux targets only.");
    }
}

pub(crate) fn scan_font_dir(dir: &PathBuf, out: &mut Vec<SystemFont>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_font_dir(&path, out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if matches!(
            ext.to_ascii_lowercase().as_str(),
            "ttf" | "otf" | "ttc" | "woff2"
        ) {
            let family = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            out.push(SystemFont { family, path });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_platform_provides_info_and_clipboard() {
        let platform = default_platform();
        let info = platform.info();
        assert!(!info.os_name.is_empty());
        assert!(!info.default_sans_font.is_empty());

        platform.clipboard().set_text("atkcat-clipboard-test");
        assert_eq!(
            platform.clipboard().get_text().as_deref(),
            Some("atkcat-clipboard-test")
        );
    }

    #[test]
    fn platform_dirs_are_non_empty() {
        let platform = default_platform();
        assert!(!platform.cache_dir().as_os_str().is_empty());
        assert!(!platform.data_dir().as_os_str().is_empty());
    }
}

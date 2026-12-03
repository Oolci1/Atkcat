//! Windows platform backend (`atkcat-platform::win`).

use std::path::PathBuf;

use crate::{
    scan_font_dir, ClipboardBackend, FontDiscovery, MemoryClipboard, PixelFormat, PlatformBackend,
    PlatformInfo, SystemFont,
};

pub struct WindowsPlatform {
    clipboard: MemoryClipboard,
    fonts: WindowsFontDiscovery,
}

impl WindowsPlatform {
    pub fn new() -> Self {
        Self {
            clipboard: MemoryClipboard::default(),
            fonts: WindowsFontDiscovery,
        }
    }
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformBackend for WindowsPlatform {
    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            os_name: "windows",
            arch: std::env::consts::ARCH,
            preferred_pixel_format: PixelFormat::Bgra8,
            default_sans_font: "Segoe UI".to_string(),
            default_mono_font: "Consolas".to_string(),
            user_agent_platform: "Windows NT 10.0; Win64; x64",
        }
    }

    fn cache_dir(&self) -> PathBuf {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Atkcat").join("Cache");
        }
        std::env::temp_dir().join("Atkcat").join("Cache")
    }

    fn data_dir(&self) -> PathBuf {
        if let Ok(roaming) = std::env::var("APPDATA") {
            return PathBuf::from(roaming).join("Atkcat").join("Data");
        }
        std::env::temp_dir().join("Atkcat").join("Data")
    }

    fn clipboard(&self) -> &dyn ClipboardBackend {
        &self.clipboard
    }

    fn fonts(&self) -> &dyn FontDiscovery {
        &self.fonts
    }
}

pub struct WindowsFontDiscovery;

impl FontDiscovery for WindowsFontDiscovery {
    fn system_font_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        dirs.push(PathBuf::from(windir).join("Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
        dirs
    }

    fn discover_fonts(&self) -> Vec<SystemFont> {
        let mut out = Vec::new();
        for dir in self.system_font_dirs() {
            scan_font_dir(&dir, &mut out);
        }
        out
    }
}

//! Linux platform backend (`atkcat-platform::linux`).

use std::path::PathBuf;

use crate::{
    scan_font_dir, ClipboardBackend, FontDiscovery, MemoryClipboard, PixelFormat, PlatformBackend,
    PlatformInfo, SystemFont,
};

pub struct LinuxPlatform {
    clipboard: MemoryClipboard,
    fonts: LinuxFontDiscovery,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        Self {
            clipboard: MemoryClipboard::default(),
            fonts: LinuxFontDiscovery,
        }
    }
}

impl Default for LinuxPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformBackend for LinuxPlatform {
    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            os_name: "linux",
            arch: std::env::consts::ARCH,
            preferred_pixel_format: PixelFormat::Rgba8,
            default_sans_font: "DejaVu Sans".to_string(),
            default_mono_font: "DejaVu Sans Mono".to_string(),
            user_agent_platform: "X11; Linux x86_64",
        }
    }

    fn cache_dir(&self) -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("atkcat");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".cache").join("atkcat");
        }
        std::env::temp_dir().join("atkcat-cache")
    }

    fn data_dir(&self) -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("atkcat");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join("atkcat");
        }
        std::env::temp_dir().join("atkcat-data")
    }

    fn clipboard(&self) -> &dyn ClipboardBackend {
        &self.clipboard
    }

    fn fonts(&self) -> &dyn FontDiscovery {
        &self.fonts
    }
}

pub struct LinuxFontDiscovery;

impl FontDiscovery for LinuxFontDiscovery {
    fn system_font_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(&home).join(".local").join("share").join("fonts"));
            dirs.push(PathBuf::from(home).join(".fonts"));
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

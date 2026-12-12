#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    pub fn host() -> Self {
        Platform {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
        }
    }

    pub fn label(&self) -> String {
        let arch = match self.arch {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "x86",
            "arm" => "arm32",
            other => other,
        };
        let os = match self.os {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        };
        format!("{os} {arch}")
    }
}

pub fn asset_for(os: &str, arch: &str) -> Option<&'static str> {
    let asset = match (os, arch) {
        ("macos", _) => "yt-dlp_macos",
        ("windows", "x86_64") => "yt-dlp.exe",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        ("windows", "x86") => "yt-dlp_x86.exe",
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("linux", "arm") => "yt-dlp_linux_armv7l",
        _ => return None,
    };
    Some(asset)
}

pub fn binary_name_for(os: &str) -> &'static str {
    if os == "windows" {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }
}

pub fn current_asset() -> Option<&'static str> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_supported_target() {
        assert_eq!(asset_for("macos", "aarch64"), Some("yt-dlp_macos"));
        assert_eq!(asset_for("macos", "x86_64"), Some("yt-dlp_macos"));
        assert_eq!(asset_for("windows", "x86_64"), Some("yt-dlp.exe"));
        assert_eq!(asset_for("windows", "aarch64"), Some("yt-dlp_arm64.exe"));
        assert_eq!(asset_for("windows", "x86"), Some("yt-dlp_x86.exe"));
        assert_eq!(asset_for("linux", "x86_64"), Some("yt-dlp_linux"));
        assert_eq!(asset_for("linux", "aarch64"), Some("yt-dlp_linux_aarch64"));
        assert_eq!(asset_for("linux", "arm"), Some("yt-dlp_linux_armv7l"));
        assert_eq!(asset_for("freebsd", "x86_64"), None);
    }

    #[test]
    fn windows_binary_keeps_extension() {
        assert_eq!(binary_name_for("windows"), "yt-dlp.exe");
        assert_eq!(binary_name_for("macos"), "yt-dlp");
        assert_eq!(binary_name_for("linux"), "yt-dlp");
    }

    #[test]
    fn host_is_supported_and_labelled() {
        let host = Platform::host();
        assert!(current_asset().is_some(), "host {host:?} has no asset");
        assert!(!host.label().is_empty());
    }
}

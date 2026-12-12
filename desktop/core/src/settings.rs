use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::job::Mode;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub out_dir: String,
    pub mode: Mode,
    pub cobalt_enabled: bool,
    pub cobalt_instance: String,
    pub cobalt_api_key: String,
    pub ffmpeg_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            out_dir: String::new(),
            mode: Mode::Video,
            cobalt_enabled: false,
            cobalt_instance: String::new(),
            cobalt_api_key: String::new(),
            ffmpeg_path: String::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn with_out_dir(out_dir: &str) -> Settings {
        Settings {
            out_dir: out_dir.to_string(),
            ..Settings::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ydcore-settings-{tag}-{}.json", std::process::id()))
    }

    #[test]
    fn defaults_are_sane() {
        let settings = Settings::default();
        assert_eq!(settings.mode, Mode::Video);
        assert!(!settings.cobalt_enabled);
        assert_eq!(settings.ffmpeg_path, "");
    }

    #[test]
    fn round_trips_and_tolerates_partial_files() {
        let path = temp_file("roundtrip");
        let settings = Settings {
            out_dir: "/tmp/out".into(),
            mode: Mode::Mp3,
            cobalt_enabled: true,
            cobalt_instance: "https://cobalt.example".into(),
            cobalt_api_key: "key".into(),
            ffmpeg_path: "/usr/bin/ffmpeg".into(),
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);

        std::fs::write(&path, r#"{"mode":"audio"}"#).unwrap();
        let partial = Settings::load(&path);
        assert_eq!(partial.mode, Mode::Audio);
        assert_eq!(partial.out_dir, "");

        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn missing_file_is_default() {
        assert_eq!(
            Settings::load(Path::new("/definitely/not/here.json")),
            Settings::default()
        );
    }
}

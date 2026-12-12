use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::error::{msg, Error, Result};
use crate::http::{download, get_string};
use crate::platform::{asset_for, binary_name_for, Platform};

pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const LATEST_URL: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
pub const DOWNLOAD_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/download";

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub version: Option<String>,
    pub checked_at: u64,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

pub struct Manager {
    root: PathBuf,
}

impl Manager {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Manager { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn bin(&self) -> PathBuf {
        self.bin_dir().join(binary_name_for(std::env::consts::OS))
    }

    pub fn state_path(&self) -> PathBuf {
        self.root.join("ytdlp.json")
    }

    pub fn read_state(&self) -> State {
        std::fs::read_to_string(self.state_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn write_state(&self, state: &State) -> Result<()> {
        if let Some(parent) = self.state_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(self.state_path(), serde_json::to_string_pretty(state)?)?;
        Ok(())
    }

    pub fn is_installed(&self) -> bool {
        self.bin().is_file()
    }

    pub fn installed_version(&self) -> Option<String> {
        if !self.is_installed() {
            return None;
        }
        let output = Command::new(self.bin()).arg("--version").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let version = text.lines().next()?.trim().to_string();
        if version.is_empty() {
            None
        } else {
            Some(version)
        }
    }

    pub fn latest_version(&self, agent: &Agent) -> Result<String> {
        parse_tag(&get_string(
            agent,
            LATEST_URL,
            "application/vnd.github+json",
        )?)
    }

    pub fn should_check(&self, now: u64) -> bool {
        if !self.is_installed() {
            return true;
        }
        let state = self.read_state();
        if state.checked_at == 0 || state.checked_at > now {
            return true;
        }
        now >= state.checked_at.saturating_add(CHECK_INTERVAL_SECS)
    }

    pub fn install<F>(&self, agent: &Agent, tag: &str, mut progress: F) -> Result<String>
    where
        F: FnMut(u64, Option<u64>),
    {
        let platform = Platform::host();
        let asset = asset_for(platform.os, platform.arch).ok_or_else(|| {
            msg(format!(
                "no yt-dlp build for {} — supported: macOS, Windows x64/arm64/x86, Linux x64/arm64/armv7",
                platform.label()
            ))
        })?;
        let bin = self.bin();
        std::fs::create_dir_all(self.bin_dir())?;
        let part = bin.with_extension("part");
        let url = format!("{DOWNLOAD_URL}/{tag}/{asset}");
        download(agent, &url, &part, &mut progress).map_err(|e| match e {
            Error::Net(e) => msg(format!("download failed ({asset} {tag}): {e}")),
            other => other,
        })?;
        make_executable(&part)?;
        std::fs::rename(&part, &bin)?;
        let version = self.installed_version().ok_or_else(|| {
            msg("downloaded yt-dlp could not be executed on this system (missing system libraries?)")
        })?;
        self.write_state(&State {
            version: Some(version.clone()),
            checked_at: now_secs(),
        })?;
        Ok(version)
    }

    pub fn ensure<F>(&self, agent: &Agent, mut progress: F) -> Result<String>
    where
        F: FnMut(u64, Option<u64>),
    {
        if let Some(version) = self.installed_version() {
            return Ok(version);
        }
        let tag = self.latest_version(agent)?;
        self.install(agent, &tag, &mut progress)
    }

    pub fn update_if_needed<F>(&self, agent: &Agent, mut progress: F) -> Result<UpdateOutcome>
    where
        F: FnMut(u64, Option<u64>),
    {
        if !self.should_check(now_secs()) {
            return Ok(UpdateOutcome {
                version: self.installed_version(),
                updated: false,
            });
        }
        let latest = self.latest_version(agent)?;
        let current = self.installed_version();
        if current.as_deref() == Some(latest.as_str()) {
            self.write_state(&State {
                version: current.clone(),
                checked_at: now_secs(),
            })?;
            return Ok(UpdateOutcome {
                version: current,
                updated: false,
            });
        }
        let version = self.install(agent, &latest, &mut progress)?;
        Ok(UpdateOutcome {
            version: Some(version),
            updated: true,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOutcome {
    pub version: Option<String>,
    pub updated: bool,
}

pub fn parse_tag(body: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| msg(format!("unexpected response from GitHub: {e}")))?;
    let tag = value
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .ok_or_else(|| msg("GitHub response did not contain a release tag"))?
        .trim()
        .to_string();
    let valid = !tag.is_empty()
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if valid {
        Ok(tag)
    } else {
        Err(msg(format!("unexpected release tag: {tag}")))
    }
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub fn ffmpeg_name() -> &'static str {
    if std::env::consts::OS == "windows" {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

pub fn usable_ffmpeg(candidate: &Path) -> Option<PathBuf> {
    if !candidate.is_file() {
        return None;
    }
    let output = Command::new(candidate).arg("-version").output().ok()?;
    if output.status.success() {
        Some(candidate.to_path_buf())
    } else {
        None
    }
}

pub fn find_ffmpeg(explicit: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    let explicit = explicit.trim();
    if !explicit.is_empty() {
        return usable_ffmpeg(Path::new(explicit));
    }
    for dir in search_dirs {
        if let Some(found) = usable_ffmpeg(&dir.join(ffmpeg_name())) {
            return Some(found);
        }
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        if let Some(found) = usable_ffmpeg(&dir.join(ffmpeg_name())) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ydcore-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_binary_is_not_installed() {
        let manager = Manager::new(temp_root("missing"));
        assert!(!manager.is_installed());
        assert_eq!(manager.installed_version(), None);
        assert!(manager.should_check(now_secs()));
    }

    #[test]
    fn parses_release_tag() {
        assert_eq!(
            parse_tag(r#"{"tag_name":"2026.12.06","name":"yt-dlp"}"#).unwrap(),
            "2026.12.06"
        );
        assert!(parse_tag(r#"{"name":"no tag"}"#).is_err());
        assert!(parse_tag("not json").is_err());
        assert!(parse_tag(r#"{"tag_name":"../../evil"}"#).is_err());
        assert!(parse_tag(r#"{"tag_name":"  "}"#).is_err());
    }

    #[test]
    fn throttles_update_checks() {
        let manager = Manager::new(temp_root("throttle"));
        let bin = manager.bin();
        std::fs::create_dir_all(manager.bin_dir()).unwrap();
        std::fs::write(&bin, b"stub").unwrap();
        assert!(manager.should_check(1_000_000));
        manager
            .write_state(&State {
                version: Some("1".into()),
                checked_at: 1_000_000,
            })
            .unwrap();
        assert!(!manager.should_check(1_000_000 + 60));
        assert!(manager.should_check(1_000_000 + CHECK_INTERVAL_SECS));
        assert!(manager.should_check(999));
    }

    #[test]
    fn state_round_trips() {
        let manager = Manager::new(temp_root("state"));
        let state = State {
            version: Some("2026.12.06".into()),
            checked_at: 12,
        };
        manager.write_state(&state).unwrap();
        assert_eq!(manager.read_state(), state);
    }

    #[test]
    fn ffmpeg_search_skips_unusable_candidates() {
        let dir = temp_root("ffmpeg-empty");
        assert_eq!(find_ffmpeg("", std::slice::from_ref(&dir)), None);
        assert_eq!(find_ffmpeg("/definitely/not/here/ffmpeg", &[]), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn finds_ffmpeg_in_search_dir() {
        let dir = temp_root("ffmpeg");
        let fake = dir.join("ffmpeg");
        std::fs::copy("/bin/echo", &fake).unwrap();
        assert_eq!(
            find_ffmpeg("", std::slice::from_ref(&dir)),
            Some(fake.clone())
        );
        assert_eq!(find_ffmpeg(fake.to_str().unwrap(), &[]), Some(fake));
        std::fs::remove_dir_all(&dir).ok();
    }
}

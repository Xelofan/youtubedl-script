use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{msg, Result};

pub const PROGRESS_PREFIX: &str = "DLPROG ";

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Video,
    Audio,
    Mp3,
}

impl Mode {
    pub fn parse(value: &str) -> Mode {
        match value {
            "audio" => Mode::Audio,
            "mp3" => Mode::Mp3,
            _ => Mode::Video,
        }
    }

    pub fn needs_ffmpeg(self) -> bool {
        match self {
            Mode::Mp3 => true,
            Mode::Video => false,
            Mode::Audio => false,
        }
    }

    pub fn format(self, ffmpeg: bool) -> &'static str {
        match (self, ffmpeg) {
            (Mode::Video, true) => "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
            (Mode::Video, false) => "b[ext=mp4]/b",
            (Mode::Audio, _) => "ba[ext=m4a]/ba/b",
            (Mode::Mp3, _) => "ba[ext=m4a]/ba/b",
        }
    }
}

pub struct JobSpec {
    pub url: String,
    pub mode: Mode,
    pub out_dir: PathBuf,
    pub ffmpeg: bool,
}

impl JobSpec {
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = vec![
            "--ignore-config".into(),
            "--newline".into(),
            "--no-mtime".into(),
            "--no-playlist".into(),
            "--no-simulate".into(),
            "--print".into(),
            "after_move:filepath".into(),
            "--progress-template".into(),
            format!(
                "{PROGRESS_PREFIX}%(progress.downloaded_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s %(progress.eta)s"
            ),
            "--concurrent-fragments".into(),
            "4".into(),
            "--retries".into(),
            "5".into(),
            "--fragment-retries".into(),
            "5".into(),
            "-f".into(),
            self.mode.format(self.ffmpeg).into(),
            "-o".into(),
            self.output_template(),
        ];
        if self.mode == Mode::Mp3 {
            args.extend(["-x".into(), "--audio-format".into(), "mp3".into()]);
            args.extend(["--audio-quality".into(), "0".into()]);
        }
        args.push(self.url.clone());
        args
    }

    pub fn output_template(&self) -> String {
        format!(
            "{}/%(title).150s [%(id)s].%(ext)s",
            self.out_dir.to_string_lossy()
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Progress {
        downloaded: u64,
        total: Option<u64>,
        speed: Option<f64>,
        eta: Option<u64>,
    },
    File(String),
    Log(String),
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        for next in chars.by_ref() {
            if next.is_ascii_alphabetic() {
                break;
            }
        }
    }
    out
}

fn number(token: &str) -> Option<f64> {
    token
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

pub fn parse_line(raw: &str) -> Line {
    let text = strip_ansi(raw).trim().to_string();
    if let Some(rest) = text.strip_prefix(PROGRESS_PREFIX) {
        let mut fields = rest.split_whitespace();
        let downloaded = fields.next().and_then(number).unwrap_or(0.0);
        let total = fields.next().and_then(number);
        let speed = fields.next().and_then(number);
        let eta = fields.next().and_then(number);
        return Line::Progress {
            downloaded: downloaded as u64,
            total: total.map(|value| value as u64),
            speed,
            eta: eta.map(|value| value as u64),
        };
    }
    if text.is_empty() || text.starts_with('[') {
        return Line::Log(text);
    }
    let looks_like_path =
        (text.contains('/') || text.contains('\\')) && Path::new(&text).extension().is_some();
    if looks_like_path {
        Line::File(text)
    } else {
        Line::Log(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub code: Option<i32>,
    pub files: Vec<String>,
    pub cancelled: bool,
}

pub fn run<F>(bin: &Path, args: &[String], sink: F, cancel: &AtomicBool) -> Result<RunOutcome>
where
    F: Fn(Line) + Sync,
{
    let mut command = Command::new(bin);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|e| {
        msg(format!(
            "failed to start {}: {e}",
            bin.file_name().unwrap_or_default().to_string_lossy()
        ))
    })?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let files: Mutex<Vec<String>> = Mutex::new(Vec::new());

    thread::scope(|scope| -> Result<RunOutcome> {
        if let Some(stdout) = stdout {
            let sink = &sink;
            let files = &files;
            scope.spawn(move || {
                for line in BufReader::new(stdout)
                    .lines()
                    .map_while(std::result::Result::ok)
                {
                    match parse_line(&line) {
                        Line::File(path) => files.lock().unwrap().push(path),
                        other => sink(other),
                    }
                }
            });
        }
        if let Some(stderr) = stderr {
            let sink = &sink;
            scope.spawn(move || {
                for line in BufReader::new(stderr)
                    .lines()
                    .map_while(std::result::Result::ok)
                {
                    if !strip_ansi(&line).trim().is_empty() {
                        sink(Line::Log(strip_ansi(&line).trim().to_string()));
                    }
                }
            });
        }

        let mut cancelled = false;
        let code = loop {
            if cancel.load(Ordering::SeqCst) && !cancelled {
                cancelled = true;
                kill_tree(pid);
            }
            match child.try_wait()? {
                Some(status) => break status.code(),
                None => thread::sleep(Duration::from_millis(100)),
            }
        };

        Ok(RunOutcome {
            code,
            files: std::mem::take(&mut *files.lock().unwrap()),
            cancelled,
        })
    })
}

fn kill_tree(pid: u32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn spec(mode: Mode, ffmpeg: bool) -> JobSpec {
        JobSpec {
            url: "https://example.com/watch?v=abc".into(),
            mode,
            out_dir: PathBuf::from("/tmp/out"),
            ffmpeg,
        }
    }

    #[test]
    fn video_uses_merge_only_when_ffmpeg_exists() {
        let merged = spec(Mode::Video, true).args();
        let plain = spec(Mode::Video, false).args();
        assert!(merged
            .iter()
            .any(|a| a == "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b"));
        assert!(plain.iter().any(|a| a == "b[ext=mp4]/b"));
        assert!(!plain.iter().any(|a| a.contains("bv*[ext=mp4]+ba[ext=m4a]")));
    }

    #[test]
    fn audio_never_converts_without_ffmpeg() {
        let args = spec(Mode::Audio, false).args();
        assert!(!args.iter().any(|a| a == "-x"));
        assert!(args.iter().any(|a| a == "ba[ext=m4a]/ba/b"));
    }

    #[test]
    fn mp3_adds_extraction() {
        let args = spec(Mode::Mp3, true).args();
        assert!(args.iter().any(|a| a == "-x"));
        assert!(args.iter().any(|a| a == "mp3"));
        assert!(Mode::Mp3.needs_ffmpeg());
    }

    #[test]
    fn url_is_last_and_template_is_single_argument() {
        let args = spec(Mode::Video, true).args();
        assert_eq!(args.last().unwrap(), "https://example.com/watch?v=abc");
        let index = args.iter().position(|a| a == "-o").unwrap();
        assert_eq!(args[index + 1], "/tmp/out/%(title).150s [%(id)s].%(ext)s");
    }

    #[test]
    fn parses_progress_with_na_fields() {
        let line = parse_line("DLPROG 1024 4096 512.5 3");
        assert_eq!(
            line,
            Line::Progress {
                downloaded: 1024,
                total: Some(4096),
                speed: Some(512.5),
                eta: Some(3)
            }
        );
        let unknown = parse_line("DLPROG 2048 NA NA NA");
        assert_eq!(
            unknown,
            Line::Progress {
                downloaded: 2048,
                total: None,
                speed: None,
                eta: None
            }
        );
    }

    #[test]
    fn separates_paths_from_logs() {
        assert_eq!(
            parse_line("/home/user/Downloads/Song [id].m4a"),
            Line::File("/home/user/Downloads/Song [id].m4a".into())
        );
        assert_eq!(
            parse_line("C:\\Users\\x\\Downloads\\Song [id].mp4"),
            Line::File("C:\\Users\\x\\Downloads\\Song [id].mp4".into())
        );
        assert_eq!(
            parse_line("[youtube] Extracting URL"),
            Line::Log("[youtube] Extracting URL".into())
        );
        assert_eq!(parse_line("finished"), Line::Log("finished".into()));
    }

    #[test]
    fn strips_colour_codes() {
        assert_eq!(strip_ansi("\u{1b}[0;31mred\u{1b}[0m"), "red");
        assert_eq!(parse_line("\u{1b}[32mDLPROG 1 2 NA NA\u{1b}[0m"), {
            Line::Progress {
                downloaded: 1,
                total: Some(2),
                speed: None,
                eta: None,
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn runs_a_command_and_reports_files() {
        let lines = Mutex::new(Vec::new());
        let outcome = run(
            Path::new("/bin/sh"),
            &[
                "-c".to_string(),
                "echo 'DLPROG 10 100 5 NA'; echo done; echo /tmp/a.m4a".to_string(),
            ],
            |line| {
                if let Line::Progress { downloaded, .. } = &line {
                    lines.lock().unwrap().push(*downloaded);
                }
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(outcome.code, Some(0));
        assert_eq!(outcome.files, vec!["/tmp/a.m4a".to_string()]);
        assert!(!outcome.cancelled);
        assert_eq!(*lines.lock().unwrap(), vec![10]);
    }

    #[cfg(unix)]
    #[test]
    fn cancel_stops_a_long_command() {
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::SeqCst);
            });
            let outcome = run(
                Path::new("/bin/sh"),
                &["-c".to_string(), "sleep 30".to_string()],
                |_| {},
                &cancel,
            )
            .unwrap();
            assert!(outcome.cancelled);
        });
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}

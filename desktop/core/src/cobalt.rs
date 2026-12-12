use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use ureq::Agent;

use crate::error::{msg, Result};
use crate::http::{agent_any_status, download};
use crate::job::Mode;

pub const DEFAULT_FILENAME: &str = "cobalt-download";

#[derive(Debug, Clone)]
pub struct CobaltTarget {
    pub instance: String,
    pub api_key: String,
}

impl CobaltTarget {
    pub fn new(instance: &str, api_key: &str) -> Self {
        CobaltTarget {
            instance: instance.to_string(),
            api_key: api_key.to_string(),
        }
    }

    pub fn normalized(&self) -> Result<String> {
        normalize_instance(&self.instance)
    }

    pub fn is_configured(&self) -> bool {
        normalize_instance(&self.instance).is_ok()
    }
}

pub fn normalize_instance(input: &str) -> Result<String> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(msg("no cobalt instance configured"));
    }
    if trimmed.contains(char::is_whitespace) {
        return Err(msg("cobalt instance contains whitespace"));
    }
    let with_scheme = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    Ok(with_scheme)
}

pub fn build_body(url: &str, mode: Mode) -> Value {
    match mode {
        Mode::Video => json!({
            "url": url,
            "downloadMode": "auto",
            "videoQuality": "1080",
            "filenameStyle": "basic",
        }),
        Mode::Audio => json!({
            "url": url,
            "downloadMode": "audio",
            "audioFormat": "best",
            "filenameStyle": "basic",
        }),
        Mode::Mp3 => json!({
            "url": url,
            "downloadMode": "audio",
            "audioFormat": "mp3",
            "audioBitrate": "320",
            "filenameStyle": "basic",
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CobaltResult {
    Tunnel {
        url: String,
        filename: String,
    },
    Redirect {
        url: String,
        filename: String,
    },
    LocalProcessing {
        kind: String,
        tunnels: Vec<String>,
        filename: Option<String>,
    },
    Picker {
        items: Vec<String>,
    },
}

impl CobaltResult {
    pub fn direct_url(&self) -> Option<(String, String)> {
        match self {
            CobaltResult::Tunnel { url, filename } | CobaltResult::Redirect { url, filename } => {
                Some((url.clone(), filename.clone()))
            }
            _ => None,
        }
    }
}

pub fn parse(body: &str) -> Result<CobaltResult> {
    let value: Value = serde_json::from_str(body).map_err(|_| {
        msg(format!(
            "cobalt returned a non-JSON response: {}",
            snippet(body)
        ))
    })?;
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| msg(format!("cobalt response had no status: {}", snippet(body))))?;

    let filename = |value: &Value| {
        value
            .get("filename")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(DEFAULT_FILENAME)
            .to_string()
    };

    match status {
        "tunnel" | "redirect" => {
            let url = value
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| msg("cobalt response had no url"))?
                .to_string();
            let filename = filename(&value);
            if status == "tunnel" {
                Ok(CobaltResult::Tunnel { url, filename })
            } else {
                Ok(CobaltResult::Redirect { url, filename })
            }
        }
        "local-processing" => {
            let kind = value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let tunnels = strings(value.get("tunnel"));
            let filename = value
                .get("output")
                .and_then(|output| output.get("filename"))
                .and_then(Value::as_str)
                .map(str::to_string);
            Ok(CobaltResult::LocalProcessing {
                kind,
                tunnels,
                filename,
            })
        }
        "picker" => {
            let items = value
                .get("picker")
                .and_then(Value::as_array)
                .map(|picker| {
                    picker
                        .iter()
                        .filter_map(|item| item.get("url").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(CobaltResult::Picker { items })
        }
        "error" => {
            let error = value.get("error");
            let code = error
                .and_then(|error| error.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let context = error
                .and_then(|error| error.get("context"))
                .map(|context| context.to_string())
                .unwrap_or_default();
            Err(msg(format!("cobalt error: {code} {context}")
                .trim()
                .to_string()))
        }
        other => Err(msg(format!("cobalt returned unknown status: {other}"))),
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn snippet(body: &str) -> String {
    let text: String = body.chars().take(200).collect();
    text.trim().to_string()
}

pub fn request(target: &CobaltTarget, url: &str, mode: Mode) -> Result<CobaltResult> {
    let instance = target.normalized()?;
    let agent = agent_any_status();
    let mut request = agent
        .post(&format!("{instance}/"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json");
    if !target.api_key.trim().is_empty() {
        request = request.header(
            "Authorization",
            format!("Api-Key {}", target.api_key.trim()),
        );
    }
    let mut response = request
        .send_json(build_body(url, mode))
        .map_err(|e| msg(format!("could not reach {instance}: {e}")))?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string()?;
    if status >= 400 {
        return Err(msg(format!(
            "{instance} answered HTTP {status}: {}",
            snippet(&body)
        )));
    }
    parse(&body)
}

pub fn safe_filename(name: &str, fallback: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches('.');
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    let cleaned = if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    };
    if cleaned.chars().count() > 150 {
        cleaned.chars().take(150).collect()
    } else {
        cleaned
    }
}

pub fn fetch_file<F>(
    agent: &Agent,
    url: &str,
    filename: &str,
    out_dir: &Path,
    progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    std::fs::create_dir_all(out_dir)?;
    let dest = out_dir.join(safe_filename(filename, DEFAULT_FILENAME));
    download(agent, url, &dest, progress)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_instance_input() {
        assert_eq!(
            normalize_instance("example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            normalize_instance(" https://cobalt.example.org/ ").unwrap(),
            "https://cobalt.example.org"
        );
        assert_eq!(
            normalize_instance("http://10.0.0.5:9000").unwrap(),
            "http://10.0.0.5:9000"
        );
        assert!(normalize_instance("   ").is_err());
        assert!(normalize_instance("not a url").is_err());
    }

    #[test]
    fn builds_mode_specific_bodies() {
        let video = build_body("https://youtu.be/x", Mode::Video);
        assert_eq!(video["downloadMode"], "auto");
        assert_eq!(video["videoQuality"], "1080");

        let audio = build_body("https://youtu.be/x", Mode::Audio);
        assert_eq!(audio["downloadMode"], "audio");
        assert_eq!(audio["audioFormat"], "best");

        let mp3 = build_body("https://youtu.be/x", Mode::Mp3);
        assert_eq!(mp3["audioFormat"], "mp3");
        assert_eq!(mp3["audioBitrate"], "320");
    }

    #[test]
    fn parses_tunnel_and_redirect() {
        assert_eq!(
            parse(r#"{"status":"tunnel","url":"https://i/1","filename":"a.mp4"}"#).unwrap(),
            CobaltResult::Tunnel {
                url: "https://i/1".into(),
                filename: "a.mp4".into()
            }
        );
        assert_eq!(
            parse(r#"{"status":"redirect","url":"https://i/2"}"#).unwrap(),
            CobaltResult::Redirect {
                url: "https://i/2".into(),
                filename: DEFAULT_FILENAME.into()
            }
        );
    }

    #[test]
    fn parses_error_picker_and_local_processing() {
        let error = parse(r#"{"status":"error","error":{"code":"api.rate-limit.exceeded"}}"#)
            .unwrap_err()
            .to_string();
        assert!(error.contains("api.rate-limit.exceeded"));

        assert_eq!(
            parse(r#"{"status":"picker","picker":[{"url":"u1"},{"url":"u2"}]}"#).unwrap(),
            CobaltResult::Picker {
                items: vec!["u1".into(), "u2".into()]
            }
        );

        assert_eq!(
            parse(
                r#"{"status":"local-processing","type":"merge","tunnel":["t1","t2"],"output":{"filename":"out.mp4"}}"#
            )
            .unwrap(),
            CobaltResult::LocalProcessing {
                kind: "merge".into(),
                tunnels: vec!["t1".into(), "t2".into()],
                filename: Some("out.mp4".into())
            }
        );

        assert!(parse("<html>oops</html>").is_err());
        assert!(parse(r#"{"status":"wat"}"#).is_err());
    }

    #[test]
    fn keeps_filenames_inside_the_output_dir() {
        assert_eq!(safe_filename("../../etc/passwd", "fallback"), "passwd");
        assert_eq!(safe_filename("C:\\tmp\\a.mp4", "fallback"), "a.mp4");
        assert_eq!(safe_filename("  ..  ", "fallback"), "fallback");
        assert_eq!(safe_filename("a<b>c|.mp4", "fallback"), "a_b_c_.mp4");
        assert_eq!(safe_filename(&"x".repeat(400), "fallback").len(), 150);
    }
}

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State as TauriState};
use tauri_plugin_dialog::DialogExt;
use ydcore::{
    cobalt_request, fetch_file, find_ffmpeg, run as run_process, Agent as HttpAgent, CobaltResult,
    CobaltTarget, JobSpec, Line, Manager as YtdlpManager, Mode, Settings, DEFAULT_FILENAME,
};

const PROGRESS_THROTTLE: Duration = Duration::from_millis(250);

struct AppState {
    root: PathBuf,
    settings_path: PathBuf,
    settings: Mutex<Settings>,
    http: HttpAgent,
    busy: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    ffmpeg: Mutex<Option<PathBuf>>,
}

#[derive(Serialize, Clone)]
struct Snapshot {
    platform: String,
    app_version: String,
    ytdlp_version: Option<String>,
    ytdlp_installed: bool,
    ffmpeg: Option<String>,
    settings: Settings,
    out_dir: String,
    data_dir: String,
    busy: bool,
}

#[derive(Serialize, Clone)]
#[serde(tag = "state", rename_all = "camelCase")]
enum YtdlpEvent {
    Checking,
    Downloading { downloaded: u64, total: Option<u64> },
    Ready { version: String, updated: bool },
    Error { message: String },
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum JobEvent {
    Started {
        url: String,
    },
    Progress {
        url: String,
        downloaded: u64,
        total: Option<u64>,
        speed: Option<f64>,
        eta: Option<u64>,
    },
    Log {
        url: String,
        line: String,
    },
    File {
        url: String,
        path: String,
    },
    Failed {
        url: String,
        message: String,
    },
    Finished {
        cancelled: bool,
        saved: Vec<String>,
        failed: usize,
    },
}

struct JobContext {
    app: AppHandle,
    manager_root: PathBuf,
    http: HttpAgent,
    out_dir: PathBuf,
    mode: Mode,
    ffmpeg: Option<PathBuf>,
    cobalt: Option<CobaltTarget>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
}

fn emit(app: &AppHandle, event: JobEvent) {
    let _ = app.emit("job", event);
}

fn emit_ytdlp(app: &AppHandle, event: YtdlpEvent) {
    let _ = app.emit("ytdlp", event);
}

fn resolve_out_dir(app: &AppHandle, settings: &Settings) -> PathBuf {
    let configured = settings.out_dir.trim();
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    app.path()
        .download_dir()
        .or_else(|_| app.path().home_dir())
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn search_dirs(app: &AppHandle, root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join("bin")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    let _ = app;
    dirs
}

fn detect_ffmpeg(app: &AppHandle, state: &AppState, settings: &Settings) -> Option<PathBuf> {
    let dirs = search_dirs(app, &state.root);
    find_ffmpeg(&settings.ffmpeg_path, &dirs)
}

#[tauri::command]
fn snapshot(app: AppHandle, state: TauriState<'_, AppState>) -> Snapshot {
    let settings = state.settings.lock().unwrap().clone();
    let manager = YtdlpManager::new(&state.root);
    let ffmpeg = state.ffmpeg.lock().unwrap().clone();
    Snapshot {
        platform: ydcore::Platform::host().label(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        ytdlp_version: manager.installed_version(),
        ytdlp_installed: manager.is_installed(),
        ffmpeg: ffmpeg.map(|path| path.to_string_lossy().to_string()),
        out_dir: resolve_out_dir(&app, &settings)
            .to_string_lossy()
            .to_string(),
        settings,
        data_dir: state.root.to_string_lossy().to_string(),
        busy: state.busy.load(Ordering::SeqCst),
    }
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    state: TauriState<'_, AppState>,
    settings: Settings,
) -> Result<Snapshot, String> {
    settings
        .save(&state.settings_path)
        .map_err(|e| e.to_string())?;
    {
        let mut guard = state.settings.lock().unwrap();
        *guard = settings.clone();
    }
    let detected = detect_ffmpeg(&app, &state, &settings);
    {
        let mut guard = state.ffmpeg.lock().unwrap();
        *guard = detected;
    }
    Ok(snapshot(app, state))
}

fn spawn_ytdlp_update(app: AppHandle, root: PathBuf, http: HttpAgent, force: bool) {
    std::thread::spawn(move || {
        let manager = YtdlpManager::new(&root);
        let installed = manager.installed_version();
        if installed.is_some() && !force && !manager.should_check(ydcore::now_secs()) {
            return;
        }
        emit_ytdlp(&app, YtdlpEvent::Checking);
        let progress_app = app.clone();
        let mut last_emit = Instant::now();
        let progress = move |downloaded: u64, total: Option<u64>| {
            if last_emit.elapsed() < PROGRESS_THROTTLE {
                return;
            }
            last_emit = Instant::now();
            emit_ytdlp(&progress_app, YtdlpEvent::Downloading { downloaded, total });
        };
        let result = if installed.is_none() || force {
            manager
                .latest_version(&http)
                .and_then(|tag| manager.install(&http, &tag, progress))
                .map(|version| (version, true))
        } else {
            manager
                .update_if_needed(&http, progress)
                .and_then(|outcome| match outcome.version {
                    Some(version) => Ok((version, outcome.updated)),
                    None => Err(ydcore::Error::Msg("yt-dlp is not installed".into())),
                })
        };
        match result {
            Ok((version, updated)) => emit_ytdlp(&app, YtdlpEvent::Ready { version, updated }),
            Err(error) => emit_ytdlp(
                &app,
                YtdlpEvent::Error {
                    message: error.to_string(),
                },
            ),
        }
    });
}

#[tauri::command]
fn start_ytdlp_update(
    app: AppHandle,
    state: TauriState<'_, AppState>,
    force: bool,
) -> Result<(), String> {
    spawn_ytdlp_update(app, state.root.clone(), state.http.clone(), force);
    Ok(())
}
#[tauri::command]
fn cancel_job(state: TauriState<'_, AppState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    if !target.exists() {
        return Err(format!("{path} does not exist"));
    }
    let mut command = if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg(&target);
        command
    } else if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("explorer");
        command.arg(&target);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(&target);
        command
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open {path}: {e}"))
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|path| path.into_path().ok())
        .map(|path| path.to_string_lossy().to_string())
}

#[tauri::command]
fn start_job(
    app: AppHandle,
    state: TauriState<'_, AppState>,
    urls: Vec<String>,
    mode: String,
    via: String,
) -> Result<(), String> {
    let mut cleaned: Vec<String> = Vec::new();
    for url in urls {
        let url = url.trim().to_string();
        if !url.is_empty() && !cleaned.contains(&url) {
            cleaned.push(url);
        }
    }
    if cleaned.is_empty() {
        return Err("add at least one link".into());
    }
    if cleaned.len() > 50 {
        return Err("at most 50 links per run".into());
    }
    if state
        .busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("a download is already running".into());
    }

    let settings = state.settings.lock().unwrap().clone();
    let mode = Mode::parse(&mode);
    let ffmpeg = state.ffmpeg.lock().unwrap().clone();
    if mode.needs_ffmpeg() && ffmpeg.is_none() {
        state.busy.store(false, Ordering::SeqCst);
        return Err("MP3 export needs ffmpeg — set its path in Settings first".into());
    }

    let cobalt = if via == "cobalt" {
        if !settings.cobalt_enabled {
            state.busy.store(false, Ordering::SeqCst);
            return Err("cobalt is disabled — enable it in Settings".into());
        }
        Some(CobaltTarget::new(
            &settings.cobalt_instance,
            &settings.cobalt_api_key,
        ))
    } else {
        None
    };

    let out_dir = resolve_out_dir(&app, &settings);
    if let Err(error) = std::fs::create_dir_all(&out_dir) {
        state.busy.store(false, Ordering::SeqCst);
        return Err(format!("cannot use {}: {error}", out_dir.display()));
    }

    state.cancel.store(false, Ordering::SeqCst);
    let context = JobContext {
        app: app.clone(),
        manager_root: state.root.clone(),
        http: state.http.clone(),
        out_dir,
        mode,
        ffmpeg,
        cobalt,
        cancel: state.cancel.clone(),
        busy: state.busy.clone(),
    };
    std::thread::spawn(move || run_jobs(context, cleaned));
    Ok(())
}

fn run_jobs(context: JobContext, urls: Vec<String>) {
    let mut saved: Vec<String> = Vec::new();
    let mut failed = 0usize;
    for url in &urls {
        if context.cancel.load(Ordering::SeqCst) {
            break;
        }
        emit(&context.app, JobEvent::Started { url: url.clone() });
        let result = if context.cobalt.is_some() {
            download_with_cobalt(&context, url)
        } else {
            download_with_ytdlp(&context, url)
        };
        match result {
            Ok(paths) => {
                for path in paths {
                    saved.push(path.clone());
                    emit(
                        &context.app,
                        JobEvent::File {
                            url: url.clone(),
                            path,
                        },
                    );
                }
            }
            Err(message) => {
                if !context.cancel.load(Ordering::SeqCst) {
                    failed += 1;
                    emit(
                        &context.app,
                        JobEvent::Failed {
                            url: url.clone(),
                            message,
                        },
                    );
                }
            }
        }
    }
    emit(
        &context.app,
        JobEvent::Finished {
            cancelled: context.cancel.load(Ordering::SeqCst),
            saved,
            failed,
        },
    );
    context.busy.store(false, Ordering::SeqCst);
}

fn download_with_ytdlp(context: &JobContext, url: &str) -> Result<Vec<String>, String> {
    let manager = YtdlpManager::new(&context.manager_root);
    let bin = manager.bin();
    if !bin.is_file() {
        return Err("yt-dlp is not installed yet".into());
    }
    let spec = JobSpec {
        url: url.to_string(),
        mode: context.mode,
        out_dir: context.out_dir.clone(),
        ffmpeg: context.ffmpeg.is_some(),
    };

    let app = context.app.clone();
    let tag = url.to_string();
    let last = Mutex::new(Instant::now() - PROGRESS_THROTTLE);
    let emit_progress =
        |downloaded: u64, total: Option<u64>, speed: Option<f64>, eta: Option<u64>| {
            let mut guard = last.lock().unwrap();
            let complete = total.map_or(false, |total| downloaded >= total);
            if !complete && guard.elapsed() < PROGRESS_THROTTLE {
                return;
            }
            *guard = Instant::now();
            drop(guard);
            emit(
                &app,
                JobEvent::Progress {
                    url: tag.clone(),
                    downloaded,
                    total,
                    speed,
                    eta,
                },
            );
        };

    let outcome = run_process(
        &bin,
        &spec.args(),
        |line| match line {
            Line::Progress {
                downloaded,
                total,
                speed,
                eta,
            } => emit_progress(downloaded, total, speed, eta),
            Line::File(_) => {}
            Line::Log(line) => {
                if !line.trim().is_empty() {
                    emit(
                        &app,
                        JobEvent::Log {
                            url: tag.clone(),
                            line,
                        },
                    );
                }
            }
        },
        &context.cancel,
    )
    .map_err(|e| e.to_string())?;

    if outcome.cancelled {
        return Ok(outcome.files);
    }
    if outcome.files.is_empty() {
        if let Some(code) = outcome.code {
            if code != 0 {
                return Err(format!("yt-dlp exited with code {code}"));
            }
        }
    }
    Ok(outcome.files)
}

fn download_with_cobalt(context: &JobContext, url: &str) -> Result<Vec<String>, String> {
    let target = context
        .cobalt
        .as_ref()
        .ok_or_else(|| "cobalt is not configured".to_string())?;
    let result = cobalt_request(target, url, context.mode).map_err(|e| e.to_string())?;

    match result {
        CobaltResult::Tunnel {
            url: file_url,
            filename,
        }
        | CobaltResult::Redirect {
            url: file_url,
            filename,
        } => {
            let saved = fetch_with_progress(context, url, &file_url, &filename)?;
            Ok(vec![saved])
        }
        CobaltResult::Picker { items } => {
            if items.len() == 1 {
                let saved = fetch_with_progress(context, url, &items[0], DEFAULT_FILENAME)?;
                Ok(vec![saved])
            } else {
                Err(format!(
                    "this cobalt link contains {} items — download them with yt-dlp instead",
                    items.len()
                ))
            }
        }
        CobaltResult::LocalProcessing {
            kind,
            tunnels,
            filename,
        } => {
            let only = tunnels
                .first()
                .ok_or_else(|| "cobalt returned no media links".to_string())?;
            if tunnels.len() > 1 {
                return Err(format!(
                    "this cobalt instance requires local {kind} of {} streams — use yt-dlp instead",
                    tunnels.len()
                ));
            }
            emit(
                &context.app,
                JobEvent::Log {
                    url: url.to_string(),
                    line: format!("cobalt: saving raw {kind} stream without remux"),
                },
            );
            let saved = fetch_with_progress(
                context,
                url,
                only,
                filename.as_deref().unwrap_or(DEFAULT_FILENAME),
            )?;
            Ok(vec![saved])
        }
    }
}

fn fetch_with_progress(
    context: &JobContext,
    url: &str,
    file_url: &str,
    filename: &str,
) -> Result<String, String> {
    let app = context.app.clone();
    let tag = url.to_string();
    let last = Mutex::new(Instant::now() - PROGRESS_THROTTLE);
    let saved = fetch_file(
        &context.http,
        file_url,
        filename,
        &context.out_dir,
        |downloaded, total| {
            let mut guard = last.lock().unwrap();
            let complete = total.map_or(false, |total| downloaded >= total);
            if !complete && guard.elapsed() < PROGRESS_THROTTLE {
                return;
            }
            *guard = Instant::now();
            drop(guard);
            emit(
                &app,
                JobEvent::Progress {
                    url: tag.clone(),
                    downloaded,
                    total,
                    speed: None,
                    eta: None,
                },
            );
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(saved.to_string_lossy().to_string())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let root = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            std::fs::create_dir_all(&root).ok();
            let settings_path = root.join("settings.json");
            let settings = Settings::load(&settings_path);
            let http = ydcore::agent();
            let dirs = search_dirs(app.handle(), &root);
            let ffmpeg = find_ffmpeg(&settings.ffmpeg_path, &dirs);
            let http_for_update = http.clone();
            app.manage(AppState {
                root: root.clone(),
                settings_path,
                settings: Mutex::new(settings),
                http,
                busy: Arc::new(AtomicBool::new(false)),
                cancel: Arc::new(AtomicBool::new(false)),
                ffmpeg: Mutex::new(ffmpeg),
            });
            spawn_ytdlp_update(app.handle().clone(), root, http_for_update, false);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            save_settings,
            start_ytdlp_update,
            start_job,
            cancel_job,
            pick_folder,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the window");
}

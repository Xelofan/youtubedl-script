mod cobalt;
mod error;
mod http;
mod job;
mod platform;
mod settings;
mod ytdlp;

pub use cobalt::{
    build_body, fetch_file, normalize_instance, request as cobalt_request, safe_filename,
    CobaltResult, CobaltTarget, DEFAULT_FILENAME,
};
pub use error::{Error, Result};
pub use http::{agent, download, get_string};
pub use job::{parse_line, run, strip_ansi, JobSpec, Line, Mode, RunOutcome, PROGRESS_PREFIX};
pub use platform::{asset_for, binary_name_for, current_asset, Platform};
pub use settings::Settings;
pub use ureq::Agent;
pub use ytdlp::{
    ffmpeg_name, find_ffmpeg, now_secs, parse_tag, usable_ffmpeg, Manager, State, UpdateOutcome,
    CHECK_INTERVAL_SECS, DOWNLOAD_URL, LATEST_URL,
};

# yt-dlp Desktop (demo)

A minimal cross-platform front-end for yt-dlp. No Electron, no runtime install, no
background service: one small binary that keeps its own yt-dlp up to date, downloads
video/audio, and can optionally fall back to a [cobalt](https://github.com/imputnet/cobalt) instance.

This is a working demo, not a finished product — see [Caveats](#caveats).

## Why this stack

The hard requirement is "GUI, cross-platform, nothing to install, not Electron". That rules out
Electron (100+ MB, ships Chromium, huge RAM), and it rules out Python/Qt bundles if you want a
small single download. The realistic options were:

| Option | Download size | RAM (idle) | Install needed | Effort |
| --- | --- | --- | --- | --- |
| Electron + wrapper | 90–150 MB | 150–300 MB | none | easy, heavy |
| **Tauri 2 (this)** | **~7–15 MB app**, OS webview | **~50–90 MB** | none | medium |
| Go + `webview_go` | ~8 MB binary | ~50 MB | needs libwebkit2gtk on Linux | medium |
| Go + local web server + browser tab | ~8 MB binary | browser tab | none | easiest, but not a real app window |
| Python + PyQt/Tk | 40–80 MB | 80–150 MB | none, but fragile on macOS | easy-ish |

Tauri wins because it uses the webview that already ships with the OS: WKWebView on macOS,
WebView2 on Windows 11, WebKitGTK on Linux. You write the UI in plain HTML/CSS/JS and the
logic in Rust. There is no Node build step here — `ui/` is served as-is, so `npm` is not a
dependency of this project at all.

The Go + browser-tab option is genuinely the *simplest* thing that could work if you want
zero webview dependencies; it just doesn't feel like an app. If Tauri turns out to be too
much build plumbing for you, that's the fallback I'd pick.

## What it does

- Paste one or more links, pick a mode, hit Download.
- Three modes: **Video (mp4)**, **Audio (m4a)** — no re-encoding, works without ffmpeg — and
  **MP3** (needs ffmpeg).
- Downloads run as real child processes with per-URL progress bars, speed, ETA, live log and
  a working Stop button (the whole process group is killed, so no orphaned ffmpeg).
- yt-dlp is **managed by the app**: first launch fetches the right build for your CPU
  (`yt-dlp_macos`, `yt-dlp.exe` / `yt-dlp_arm64.exe`, `yt-dlp_linux` / `_aarch64`) into the app
  data dir, `chmod +x`-es it, verifies it by running `--version`, and re-checks the release tag
  at most once per 24 h. Updates never block downloads and never touch your system PATH.
- **cobalt** is used as an alternative downloader when you enable it in Settings. It is a hard
  fallback: yt-dlp stays the default. Also handles cobalt's `tunnel`, `redirect`, `picker` and
  `local-processing` response shapes, plus `Api-Key` auth for private instances.
- Settings (output folder, ffmpeg path, cobalt instance/key) persist to a JSON file in the app
  data dir.

## Zero-install story

| Platform | Artifact | What the user does |
| --- | --- | --- |
| macOS 12+ (arm64) | `yt-dlp Desktop.app` inside a `.zip`, or the `.dmg` | unzip, drag to `/Applications` (optional), open. Unsigned: first launch needs right-click → Open, or `xattr -dr com.apple.quarantine "yt-dlp Desktop.app"` |
| Windows 11 x64 | `ytdlp-desktop.exe` (`*_portable.zip`), or the NSIS installer | unzip anywhere and run. WebView2 already ships with Win11 |
| Linux x64 | `.AppImage` | `chmod +x` and run. It carries its own WebKitGTK, so it works on distros without `webkit2gtk-4.1` |
| Linux x64 | `.deb` | small (a few MB), but needs `libwebkit2gtk-4.1-0` from your distro |

Sizes: the app itself is roughly 7–15 MB. The AppImage is much bigger (typically 70–100 MB)
because it bundles WebKitGTK; the `.deb`, `.app` and `.exe` rely on the OS webview instead and
stay small. For comparison, the same thing in Electron starts around 90 MB before your code.

The first launch of the app downloads yt-dlp itself (40 MB standalone Linux build, 37 MB macOS,
23 MB Windows). That download is the only network cost of "installing" it.

## Build from source

You need Rust (stable) and `tauri-cli`:

```bash
cargo install tauri-cli --version "^2" --locked
cd desktop/src-tauri
cargo tauri build
```

Linux also needs the webview dev packages:

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

`cargo tauri dev` runs it hot-reloaded. Output lands in `desktop/target/release/bundle/`.

Cross-platform builds are not practical from one machine — `.github/workflows/desktop.yml`
builds all three on GitHub runners (macOS arm64, Ubuntu 22.04, Windows) and uploads the
artifacts, which download as zip files. Run it from the Actions tab, or push a tag if you want
to attach the bundles to a release.

## Where things live

The app data dir comes from Tauri's `app_data_dir` for identifier `com.xelofan.ytdlpdesktop`:

- macOS: `~/Library/Application Support/com.xelofan.ytdlpdesktop`
- Linux: `~/.local/share/com.xelofan.ytdlpdesktop`
- Windows: `%APPDATA%\com.xelofan.ytdlpdesktop`

It contains `settings.json`, `ytdlp.json` (last known version + timestamp) and `bin/yt-dlp`.
Deleting that folder is a full reset. Downloads go to the configured folder, defaulting to your
`Downloads` directory.

## ffmpeg

Optional, and detected automatically (app `bin/` dir, the folder next to the executable, then
`PATH`). Set an explicit path in Settings if you keep it somewhere else.

Without ffmpeg the app stays fully usable: video picks a single-file mp4 stream and audio saves
the native `.m4a` stream — no muxing or transcoding. With ffmpeg you get merged best-video +
best-audio and MP3 export (the MP3 button stays disabled until ffmpeg is found).

I deliberately did **not** auto-download ffmpeg: every platform gets its static builds from a
different third-party host with unstable URLs, and bundling it would add ~70 MB to a demo whose
whole point is being small.

## cobalt

Enable it in Settings and point it at an instance. Two things matter:

1. `api.cobalt.tools` is bot-protected and its docs explicitly say it is not for use by other
   projects. Self-host an instance, or ask an instance owner for access.
2. If the instance requires auth, put the token in the API key field — it is sent as
   `Authorization: Api-Key <token>`.

Limitations that come from cobalt's API, not from this app: `local-processing` responses that
need a merge of several streams are refused with a message (use yt-dlp for those), and
single-stream `local-processing` results are saved as-is without remuxing.

## Caveats

- **Unsigned builds.** macOS will quarantine the app; Windows SmartScreen will warn. Signing and
  notarization is a paid-account + CI-secrets job, out of scope for a demo.
- **YouTube keeps moving.** Current yt-dlp warns that YouTube extraction wants a JavaScript
  runtime for some formats. The app surfaces yt-dlp's warnings in the log pane; if a video fails,
  that warning is usually the reason.
- **Playlists are off** (`--no-playlist`) so a `&list=` URL doesn't silently download hundreds of
  files.
- **Linux desktop support is "best effort"**: Tauri v2 requires webkit2gtk-4.1, which is not on
  every distro. That's why the AppImage is the suggested Linux artifact.
- CI builds macOS **arm64 only**. Add `x86_64-apple-darwin` to the matrix if you need Intel Macs.
- No download history, no subtitles, no format picker, no cookie import. It is a demo of the
  architecture, not a yt-dlp GUI replacement.

## Layout

```
desktop/
  core/            Rust library: yt-dlp download/verify/update, cobalt client, job args,
                   progress-line parsing, process supervision. No GUI dependency, so it is
                   fully testable on a headless machine.
  src-tauri/       Tauri shell: window, commands, event plumbing, settings, folder picking.
  ui/              Plain HTML/CSS/JS. No bundler, no node_modules.
  tools/           gen_icons.py — regenerates the PNG/ICO/ICNS icons (pure stdlib Python).
```

Interesting bits, if you only read two files: `core/src/ytdlp.rs` (self-managing binary) and
`core/src/job.rs` (arg building, progress parsing, cancellation).

## Tests

```bash
cd desktop
cargo test -p ydcore                                    # 26 unit tests, no network
cargo test -p ydcore --test live -- --ignored --nocapture  # real download of yt-dlp
```

The unit tests cover platform → asset mapping, format selection with/without ffmpeg, progress
and log line parsing, ANSI stripping, cobalt response parsing, filename sanitising, settings
round-trips, the 24 h update throttle, and process cancellation. The ignored test installs the
real yt-dlp from GitHub and runs it, which is how the download path was verified end to end.

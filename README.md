# YouTubeDL Script

## Desktop app (work in progress)

`desktop/` contains a cross-platform desktop version of this project: a small Tauri 2 app that
manages its own yt-dlp, downloads video/audio, and can fall back to a cobalt instance. No
Electron, no installer, no runtime: macOS (arm64), Windows 11 and Linux (AppImage / deb).

Build it, or let GitHub Actions produce the binaries:

```bash
cargo install tauri-cli --version "^2" --locked
cd desktop/src-tauri && cargo tauri build
```

See **[desktop/README.md](desktop/README.md)** for the design rationale, the portable artifacts,
ffmpeg/cobalt notes and the known caveats. The batch script below still works as before.

---

## Batch script (original)

##### How to download:
1) Download the [latest version](https://github.com/Xelofan/youtubedl-script/archive/refs/heads/master.zip)!
2) Extract the files somewhere!
3) Install [Microsoft Visual C++ 2010 Redistributable Package (x86)](https://www.microsoft.com/en-US/download/details.aspx?id=5555) if you don't have it.

##### How to use:
- Open **AUDIO.bat** or **VIDEO.bat**.
- At the first launch the script will download YT-DLP (a fork of YouTube-DL) and will create an AUDIO or a VIDEO folder.
- You can paste the URL with *RIGHT CLICK*. Here are the [supported websites](https://ytdl-org.github.io/youtube-dl/supportedsites.html).
- If there's a new version available of yt-dlp or the script, it will be automatically downloaded.

##### Note:
- The script has only been tested on Windows 10/11 Pro.

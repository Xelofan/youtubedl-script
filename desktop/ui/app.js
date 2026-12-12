const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const el = (id) => document.getElementById(id);

const state = {
  snapshot: null,
  mode: "video",
  via: "ytdlp",
  busy: false,
  rows: new Map(),
};

function shortUrl(url) {
  return url.replace(/^https?:\/\/(www\.)?/, "");
}

function formatBytes(value) {
  if (!value || value <= 0) return "";
  const units = ["B", "KB", "MB", "GB"];
  let size = value;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${size.toFixed(size >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function formatEta(seconds) {
  if (!seconds || seconds <= 0) return "";
  const minutes = Math.floor(seconds / 60);
  const rest = Math.round(seconds % 60);
  return minutes > 0 ? `${minutes}m ${rest}s` : `${rest}s`;
}

function setBadge(node, text, tone) {
  node.textContent = text;
  node.className = `badge${tone ? ` ${tone}` : ""}`;
}

function setHint(text) {
  el("hint").textContent = text || "";
}

function setBusy(busy) {
  state.busy = busy;
  el("start").disabled = busy;
  el("cancel").disabled = !busy;
  el("urls").disabled = busy;
}

function row(url) {
  let node = state.rows.get(url);
  if (node) return node;
  node = document.createElement("li");
  node.innerHTML = `
    <span class="url"></span>
    <span class="meta">queued</span>
    <span class="bar"><i></i></span>`;
  node.querySelector(".url").textContent = shortUrl(url);
  node.title = url;
  node.dataset.url = url;
  el("queue").appendChild(node);
  state.rows.set(url, node);
  return node;
}

function setMeta(url, text) {
  row(url).querySelector(".meta").textContent = text;
}

function setProgress(url, fraction) {
  const bar = row(url).querySelector(".bar > i");
  bar.style.width = `${Math.max(0, Math.min(100, fraction * 100)).toFixed(1)}%`;
}

function appendLog(text) {
  const log = el("log");
  log.textContent += `${text}\n`;
  if (log.textContent.length > 40000) {
    log.textContent = log.textContent.slice(-20000);
  }
  log.scrollTop = log.scrollHeight;
}

function render(snapshot) {
  state.snapshot = snapshot;
  setBadge(el("platform"), snapshot.platform, "muted");
  if (snapshot.ytdlp_version) {
    setBadge(el("ytdlp-version"), `yt-dlp ${snapshot.ytdlp_version}`, "ok");
  } else {
    setBadge(el("ytdlp-version"), "yt-dlp missing", "warn");
  }
  el("out-dir").textContent = snapshot.out_dir;
  el("mode-mp3").disabled = !snapshot.ffmpeg;
  el("mode-mp3").title = snapshot.ffmpeg ? "" : "ffmpeg not found — set its path in Settings";
  const cobalt = snapshot.settings.cobalt_enabled;
  el("via-cobalt").hidden = !cobalt;
  if (!cobalt && state.via === "cobalt") selectVia("ytdlp");
  if (state.mode === "mp3" && !snapshot.ffmpeg) selectMode("video");
  if (!snapshot.ytdlp_installed) {
    setHint("downloading yt-dlp for the first time…");
  }
}

function selectMode(mode) {
  state.mode = mode;
  for (const button of el("modes").querySelectorAll("button")) {
    button.classList.toggle("active", button.dataset.mode === mode);
  }
}

function selectVia(via) {
  state.via = via;
  for (const button of el("sources").querySelectorAll("button")) {
    button.classList.toggle("active", button.dataset.via === via);
  }
}

async function start() {
  const urls = el("urls")
    .value.split(/\s+/)
    .map((line) => line.trim())
    .filter(Boolean);
  if (urls.length === 0) {
    setHint("paste a link first");
    return;
  }
  for (const url of urls) {
    const node = row(url);
    node.classList.remove("done", "failed");
    setMeta(url, "starting");
    setProgress(url, 0);
  }
  setBusy(true);
  setHint("");
  try {
    await invoke("start_job", { urls, mode: state.mode, via: state.via });
  } catch (error) {
    setBusy(false);
    setHint(String(error));
  }
}

async function refresh() {
  try {
    render(await invoke("snapshot"));
  } catch (error) {
    setHint(String(error));
  }
}

el("start").addEventListener("click", start);
el("cancel").addEventListener("click", () => invoke("cancel_job"));

el("modes").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (button && !button.disabled) selectMode(button.dataset.mode);
});

el("sources").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (button) selectVia(button.dataset.via);
});

el("update").addEventListener("click", () => {
  setHint("checking yt-dlp…");
  invoke("start_ytdlp_update", { force: true }).catch((error) => setHint(String(error)));
});

el("pick").addEventListener("click", async () => {
  const folder = await invoke("pick_folder");
  if (!folder) return;
  const settings = { ...state.snapshot.settings, out_dir: folder };
  render(await invoke("save_settings", { settings }));
});

el("open").addEventListener("click", () => {
  invoke("open_folder", { path: state.snapshot.out_dir }).catch((error) => setHint(String(error)));
});

el("clear").addEventListener("click", () => {
  for (const [url, node] of state.rows) {
    if (node.classList.contains("done") || node.classList.contains("failed")) {
      node.remove();
      state.rows.delete(url);
    }
  }
});

el("settings-toggle").addEventListener("click", () => {
  const settings = state.snapshot.settings;
  el("set-out-dir").value = settings.out_dir;
  el("set-ffmpeg").value = settings.ffmpeg_path;
  el("set-cobalt-enabled").checked = settings.cobalt_enabled;
  el("set-cobalt-instance").value = settings.cobalt_instance;
  el("set-cobalt-key").value = settings.cobalt_api_key;
  el("set-info").textContent = `app ${state.snapshot.app_version} · data ${state.snapshot.data_dir}`;
  el("settings").showModal();
});

el("settings").addEventListener("close", async () => {
  if (el("settings").returnValue !== "save") return;
  const settings = {
    ...state.snapshot.settings,
    out_dir: el("set-out-dir").value.trim(),
    ffmpeg_path: el("set-ffmpeg").value.trim(),
    cobalt_enabled: el("set-cobalt-enabled").checked,
    cobalt_instance: el("set-cobalt-instance").value.trim(),
    cobalt_api_key: el("set-cobalt-key").value.trim(),
  };
  try {
    render(await invoke("save_settings", { settings }));
    setHint("settings saved");
  } catch (error) {
    setHint(String(error));
  }
});

document.addEventListener("keydown", (event) => {
  const mod = event.metaKey || event.ctrlKey;
  if (mod && event.key === "Enter") {
    event.preventDefault();
    if (!state.busy) start();
  }
  if (event.key === "Escape" && state.busy) {
    invoke("cancel_job");
  }
});

listen("ytdlp", (event) => {
  const payload = event.payload;
  if (payload.state === "checking") {
    setBadge(el("ytdlp-version"), "checking…", "muted");
    setHint("checking yt-dlp release…");
  } else if (payload.state === "downloading") {
    const total = payload.total ? ` / ${formatBytes(payload.total)}` : "";
    setBadge(el("ytdlp-version"), `yt-dlp ${formatBytes(payload.downloaded)}${total}`, "muted");
  } else if (payload.state === "ready") {
    setBadge(el("ytdlp-version"), `yt-dlp ${payload.version}`, "ok");
    setHint(payload.updated ? `yt-dlp ${payload.version} ready` : "yt-dlp is up to date");
    refresh();
  } else if (payload.state === "error") {
    setBadge(el("ytdlp-version"), "yt-dlp unavailable", "warn");
    setHint(payload.message);
  }
});

listen("job", (event) => {
  const payload = event.payload;
  switch (payload.kind) {
    case "started":
      setMeta(payload.url, "starting");
      break;
    case "progress": {
      const total = payload.total || 0;
      const fraction = total > 0 ? payload.downloaded / total : 0;
      setProgress(payload.url, fraction);
      const parts = [];
      if (total > 0) parts.push(`${Math.round(fraction * 100)}%`);
      else if (payload.downloaded) parts.push(formatBytes(payload.downloaded));
      if (payload.speed) parts.push(`${formatBytes(payload.speed)}/s`);
      if (payload.eta) parts.push(`${formatEta(payload.eta)} left`);
      setMeta(payload.url, parts.join(" · ") || "downloading");
      break;
    }
    case "log":
      appendLog(payload.line);
      break;
    case "file":
      row(payload.url).classList.add("done");
      setProgress(payload.url, 1);
      setMeta(payload.url, `saved · ${payload.path.split(/[\\/]/).pop()}`);
      break;
    case "failed":
      row(payload.url).classList.add("failed");
      setMeta(payload.url, payload.message);
      appendLog(`! ${payload.url} — ${payload.message}`);
      break;
    case "finished": {
      setBusy(false);
      const saved = payload.saved.length;
      const failed = payload.failed;
      if (payload.cancelled) setHint(`stopped — ${saved} saved`);
      else if (failed === 0) setHint(`done — ${saved} file${saved === 1 ? "" : "s"}`);
      else setHint(`done — ${saved} saved, ${failed} failed`);
      break;
    }
    default:
      break;
  }
});

refresh().then(() => {
  if (state.snapshot && state.snapshot.busy) setBusy(true);
  selectMode(state.snapshot && !state.snapshot.ffmpeg && state.mode === "mp3" ? "video" : state.mode);
});

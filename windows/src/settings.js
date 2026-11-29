const invoke = window.__TAURI__.core.invoke;
const $ = (id) => document.getElementById(id);

let current = null;

function showError(error) {
  const box = $("error");
  box.textContent = String(error).replace(/^Error:\s*/, "");
  box.hidden = false;
}

function clearError() {
  $("error").hidden = true;
}

function showHint(message) {
  const box = $("hint");
  box.textContent = message;
  box.hidden = false;
}

function clearHint() {
  $("hint").hidden = true;
}

function flashSaved() {
  const saved = $("saved");
  saved.textContent = "Saved";
  saved.classList.add("show");
  window.clearTimeout(flashSaved.timer);
  flashSaved.timer = window.setTimeout(() => saved.classList.remove("show"), 1600);
}

function renderConnection(lastfm) {
  const status = $("connectionStatus");
  const connected = !!lastfm.session_key;

  if (connected) {
    status.textContent = `Connected as ${lastfm.username || "Last.fm user"}`;
    status.classList.add("connected");
  } else {
    status.textContent = "Not connected";
    status.classList.remove("connected");
  }

  $("finishBtn").hidden = connected || !lastfm.pending_token;
  $("disconnectBtn").hidden = !connected;
  $("connectBtn").textContent = connected ? "Reconnect" : "Connect Last.fm";
}

async function load() {
  current = await invoke("get_settings");
  const lastfm = current.lastfm || {};

  $("enabled").checked = !!lastfm.enabled;
  $("apiKey").value = lastfm.api_key || "";
  $("apiSecret").value = lastfm.api_secret || "";
  $("percent").value = current.scrobble?.percent ?? 50;
  $("minSeconds").value = current.scrobble?.min_seconds ?? 30;
  $("appleMusicToken").value = current.lyrics?.apple_music_token || "";
  $("storefront").value = current.lyrics?.storefront || "th";
  $("lyricsOffset").value = current.lyrics?.offset_ms ?? 0;
  $("alwaysOnTop").checked = current.ui?.always_on_top ?? true;
  $("showLyrics").checked = current.ui?.show_lyrics ?? false;
  $("desktopStyle").value = current.ui?.desktop_style || "classic";
  $("startMinimized").checked = current.general?.start_minimized ?? false;

  renderConnection(lastfm);
  window.scrollTo(0, 0);
}

function collect() {
  const percent = Math.round(Number($("percent").value) || 50);
  const minSeconds = Math.round(Number($("minSeconds").value) || 30);

  return {
    lastfm: {
      enabled: $("enabled").checked,
      api_key: $("apiKey").value.trim(),
      api_secret: $("apiSecret").value.trim(),
    },
    scrobble: {
      percent: Math.min(95, Math.max(1, percent)),
      min_seconds: Math.min(600, Math.max(1, minSeconds)),
    },
    lyrics: {
      apple_music_token: $("appleMusicToken").value.trim(),
      storefront: ($("storefront").value.trim().toLowerCase() || "th"),
      offset_ms: Math.round(Number($("lyricsOffset").value) || 0),
    },
    ui: {
      always_on_top: $("alwaysOnTop").checked,
      show_lyrics: $("showLyrics").checked,
      desktop_style: $("desktopStyle").value,
    },
    general: {
      start_minimized: $("startMinimized").checked,
    },
  };
}

async function save(silent = false) {
  current = await invoke("update_settings", { patch: collect() });
  renderConnection(current.lastfm || {});
  if (!silent) flashSaved();
}

$("saveBtn").addEventListener("click", async () => {
  clearError();
  try {
    await save();
  } catch (error) {
    showError(error);
  }
});

$("connectBtn").addEventListener("click", async () => {
  clearError();
  clearHint();
  try {
    await save(true);
    await invoke("lastfm_start_auth");
    await load();
    showHint("Authorize Musique in the browser window that just opened, then press Finish.");
  } catch (error) {
    showError(error);
  }
});

$("finishBtn").addEventListener("click", async () => {
  clearError();
  try {
    const result = await invoke("lastfm_finish_auth");
    await load();
    showHint(`Connected as ${result.username || "your Last.fm account"}.`);
  } catch (error) {
    showError(error);
  }
});

$("disconnectBtn").addEventListener("click", async () => {
  clearError();
  try {
    await invoke("lastfm_disconnect");
    await load();
    showHint("Disconnected from Last.fm.");
  } catch (error) {
    showError(error);
  }
});

$("apiLink").addEventListener("click", () => {
  invoke("open_external", { url: "https://www.last.fm/api/account/create" });
});

$("appleMusicLink").addEventListener("click", () => {
  invoke("open_external", { url: "https://music.apple.com/" });
});

load().catch(showError);

// The tray and the player's own button change the style too; keep the picker
// current so a later Save doesn't put the old one back.
window.__TAURI__.event.listen("desktop-style", (event) => {
  $("desktopStyle").value = String(event.payload || "classic");
});

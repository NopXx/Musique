/* The taskbar item — the macOS menu bar status item, drawn over the Windows
 * taskbar. Text style or Dynamic Island, from Settings › Tray. */

const tauri = window.__TAURI__;
const invoke = tauri.core.invoke;
const listen = tauri.event.listen;
const $ = (id) => document.getElementById(id);

const PLAY = "M7.5 4.8 19.5 12 7.5 19.2V4.8Z";
const PAUSE = "M6 4.5h4.4v15H6zM13.6 4.5H18v15h-4.4z";
const waveBars = [...document.querySelectorAll("#wave span")];

const state = { settings: null, track: null, playing: false, artKey: "" };

const menubar = () => state.settings?.menubar || {};

/// The same composition as the tray tooltip and the macOS menu bar text.
function textParts() {
  const m = menubar();
  const t = state.track;
  const icon = m.show_icon ? "♪" : "";
  let stateGlyph = "";
  let info = "";
  if (t) {
    if (m.show_state) stateGlyph = state.playing ? "▶" : "❙❙";
    const parts = [];
    if (m.show_track && t.title) parts.push(t.title);
    if (m.show_artist && t.artist) parts.push(t.artist);
    info = parts.join(" — ");
  } else if (!m.show_icon) {
    info = "Musique";
  }
  if (!icon && !stateGlyph && !info) info = "♪ Musique";
  // Truncate the whole label like the macOS item does.
  const max = Math.min(120, Math.max(8, m.max_length || 40));
  const label = [icon, stateGlyph, info].filter(Boolean).join(" ");
  if ([...label].length > max) {
    const prefix = [icon, stateGlyph].filter(Boolean).join(" ");
    const room = Math.max(0, max - [...prefix].length - (prefix ? 1 : 0));
    info = [...info].slice(0, room).join("") + "…";
  }
  return { icon, stateGlyph, info };
}

function render() {
  const style = menubar().style || "dynamic_island";
  document.body.className = [
    document.body.classList.contains("light") ? "light" : "dark",
    `style-${style}`,
    state.track ? "" : "idle",
    state.track?.artwork ? "has-art" : "",
    menubar().show_state === false ? "no-state" : "",
  ].filter(Boolean).join(" ");

  const { icon, stateGlyph, info } = textParts();
  $("textIcon").textContent = icon;
  $("stateBtn").textContent = stateGlyph;
  $("textInfo").textContent = info;
  $("playIcon").setAttribute("d", state.playing ? PAUSE : PLAY);

  const art = $("art");
  if (state.track?.artwork) {
    if (art.src !== state.track.artwork) art.src = state.track.artwork;
    art.hidden = false;
  } else {
    art.hidden = true;
  }

  const t = state.track;
  $("item").title = t ? `${t.title} — ${t.artist}` : "Musique";

  invoke("set_taskbar_audio", { active: style === "dynamic_island" && !!t && state.playing }).catch(() => {});
  if (!state.playing || !t) renderWave([]);
  requestAnimationFrame(reportWidth);
}

let lastWidth = 0;
function reportWidth() {
  const width = Math.ceil($("item").getBoundingClientRect().width) + 4;
  if (width !== lastWidth) {
    lastWidth = width;
    invoke("taskbar_resize", { width }).catch(() => {});
  }
}

function renderWave(bands) {
  waveBars.forEach((bar, i) => {
    const v = Math.min(1, Math.max(0, Number(bands[Math.floor((i * 10) / 7)]) || 0));
    bar.style.height = `${(3 + v * 13).toFixed(1)}px`;
  });
}

/// The island takes its tint from the cover, as on macOS.
function tintFrom(dataUrl) {
  if (!dataUrl || dataUrl === state.artKey) return;
  state.artKey = dataUrl;
  const img = new Image();
  img.onload = () => {
    const c = document.createElement("canvas");
    c.width = c.height = 16;
    const ctx = c.getContext("2d", { willReadFrequently: true });
    ctx.drawImage(img, 0, 0, 16, 16);
    const px = ctx.getImageData(0, 0, 16, 16).data;
    let r = 0, g = 0, b = 0, w = 0;
    for (let i = 0; i < px.length; i += 4) {
      const max = Math.max(px[i], px[i + 1], px[i + 2]);
      const min = Math.min(px[i], px[i + 1], px[i + 2]);
      const sat = max ? (max - min) / max : 0;
      const weight = 0.15 + sat * sat;
      r += px[i] * weight;
      g += px[i + 1] * weight;
      b += px[i + 2] * weight;
      w += weight;
    }
    if (!w) return;
    document.body.style.setProperty("--accent", `${Math.round(r / w)}, ${Math.round(g / w)}, ${Math.round(b / w)}`);
  };
  img.src = dataUrl;
}

function setTrack(track) {
  state.track = track && track.title ? track : null;
  state.playing = !!state.track?.playing;
  if (state.track?.artwork) tintFrom(state.track.artwork);
  else document.body.style.removeProperty("--accent");
  render();
}

function setTheme(theme) {
  document.body.classList.toggle("light", theme === "light");
  document.body.classList.toggle("dark", theme !== "light");
}

$("playBtn").addEventListener("click", (e) => {
  e.stopPropagation();
  invoke("player_action", { action: "playpause" });
});
$("stateBtn").addEventListener("click", (e) => {
  e.stopPropagation();
  invoke("player_action", { action: "playpause" });
});
$("item").addEventListener("click", () => invoke("taskbar_clicked"));
document.addEventListener("contextmenu", (e) => e.preventDefault());

async function start() {
  state.settings = await invoke("get_settings").catch(() => null);
  setTheme(await invoke("taskbar_theme").catch(() => "dark"));
  setTrack(await invoke("get_now_playing").catch(() => null));

  listen("now-playing", (e) => setTrack(e.payload));
  listen("playback", (e) => {
    const playing = !!e.payload?.playing;
    if (playing !== state.playing) {
      state.playing = playing;
      if (state.track) state.track.playing = playing;
      render();
    }
  });
  listen("settings-changed", (e) => {
    state.settings = e.payload;
    render();
  });
  listen("taskbar-theme", (e) => setTheme(e.payload));
  listen("audio-levels", (e) => {
    if (state.playing && state.track) renderWave(e.payload || []);
  });
  document.fonts?.ready.then(reportWidth);
}

start();

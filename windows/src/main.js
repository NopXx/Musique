/* Musique mini player — vanilla JS, no bundler.
 * Talks to the Rust side through Tauri's global API (withGlobalTauri). */

const tauri = window.__TAURI__;
const invoke = tauri
  ? tauri.core.invoke
  : async (cmd) => demoInvoke(cmd);
const listen = tauri
  ? tauri.event.listen
  : async () => () => {};

const $ = (id) => document.getElementById(id);
const titleEl = $("title");
const artistEl = $("artist");
const lyricsTitleEl = $("lyricsTitle");
const resyncBtn = $("resyncBtn");
const lyricsArtistEl = $("lyricsArtist");
const sourcePillEl = $("sourcePill");
const motionPillEl = $("motionPill");
const sourceEl = $("source");
const artworkEl = $("artwork");
const artworkVideoEl = $("artworkVideo");
const blurredBgEl = $("blurredBg");
const lyricsThumbEl = $("lyricsThumb");
const lyricsThumbPlaceholder = $("lyricsThumbPlaceholder");
const artPlaceholder = $("artPlaceholder");
const barEl = $("bar");
const fillEl = $("fill");
const elapsedEl = $("elapsed");
const totalEl = $("total");
const playIcon = $("playIcon");
const lyricsEl = $("lyrics");
const lyricsInner = $("lyricsInner");
const lyricsBtn = $("lyricsBtn");
const sourceBtn = $("sourceBtn");
const sourcePopover = $("sourcePopover");
const sourceList = $("sourceList");
const providerEl = $("provider");
const scrobbleEl = $("scrobble");
const barCoverEl = $("barCover");
const barCoverImg = $("barCoverImg");
const barCoverPlaceholder = $("barCoverPlaceholder");
const collapseArtBtn = $("collapseArtBtn");
const waveBarEls = [...document.querySelectorAll("#waveBars span")];
const sideLyricsBtn = $("sideLyricsBtn");
const styleBtn = $("styleBtn");
const styleIcon = $("styleIcon");
const fsLyricsBtn = $("fsLyricsBtn");
const artStageEl = $("artStage");

// The fullscreen player is this same page in a second window.
// The taskbar popover: always the classic card, sized and placed by Rust.
const WINDOW_LABEL = tauri?.window?.getCurrentWindow?.().label || "main";
const IS_POPOVER = WINDOW_LABEL === "popover";

const IS_FULLSCREEN =
  (tauri?.window?.getCurrentWindow?.().label || "").startsWith("fullscreen") ||
  new URLSearchParams(location.search).get("view") === "fullscreen";

const PLAY_ICON = '<path d="M7.5 4.8 19.5 12 7.5 19.2V4.8Z" fill="currentColor"/>';
const PAUSE_ICON = '<rect x="6" y="4.5" width="4.4" height="15" rx="1.2" fill="currentColor"/><rect x="13.6" y="4.5" width="4.4" height="15" rx="1.2" fill="currentColor"/>';

const state = {
  track: null,
  trackKey: "",
  artworkKey: "",
  lyricsKey: "",
  lyrics: [],
  lyricsProvider: "",
  lineEls: [],
  activeIndex: -1,
  targetIndex: -1,
  lingeringKey: "",
  position: 0,
  duration: 0,
  playing: false,
  anchor: performance.now(),
  // Clock speed used to slew toward the player's position (1 = real time).
  rate: 1,
  // Recent drift samples (player − local clock), for re-sync decisions.
  driftWindow: [],
  resyncPending: false,
  lyricsVisible: false,
  sourceMenuOpen: false,
  pinnedSource: false,
  offset: 0,
  offsetMs: 0,
  leadingSilence: 0,
  status: null,
  artworkColor: "",
  // "classic" | "card" | "compact" — the mini player's design.
  style: "classic",
  // Glass bar: the cover opened full height on the bar's left.
  artExpanded: false,
  artworkResult: null,
  lyricsLoading: false,
  idleCloseTimer: null,
  // The app settings this page reads (mini player + fullscreen options).
  settings: null,
};

const INTERLUDE_GAP = 5.0;
const SCROLL_LEAD = 0.3;
const HELD_NOTE_SECONDS = 1.0;
// Apple Music for Windows (Lossless/WASAPI) reports SMTC Position ~1.5s behind
// its internal audio & lyrics clock (measured frame-by-frame against Apple Music).
const APPLE_MUSIC_WIN_LYRICS_LEAD = 1.5;
// Re-sync: drift beyond this snaps the clock (a seek, a stall, a skipped buffer).
const SNAP_DRIFT = 1.2;
// Samples (~400 ms apart) that must all agree the clock runs ahead before
// slowing it down, so SMTC's per-second position jitter is not mistaken for drift.
const DRIFT_WINDOW = 5;
const AHEAD_TOLERANCE = 0.1;
const BEHIND_TOLERANCE = 0.05;
// Window sizes (logical px) per design, from the macOS desktop player.
const CLASSIC_SIZE = [320, 505];
const CARD_SIZE = 340;
const CARD_LYRICS_WIDTH = 300;
const BAR_WIDTH = 340;
const BAR_HEIGHT = 166;
const BAR_LYRICS_HEIGHT = 112;
const BAR_ART_GROWTH = 80;
// Matches the CSS panel transitions, so a window shrinks after its panel closes.
const PANEL_MS = 280;
const REDUCE_MOTION = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/* ── helpers ─────────────────────────────────────────────── */

const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

function formatTime(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const total = Math.floor(seconds);
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  if (minutes >= 60) {
    const hours = Math.floor(minutes / 60);
    return `${hours}:${String(minutes % 60).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
  }
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

function currentPosition() {
  if (!state.playing) return state.position;
  return state.position + ((performance.now() - state.anchor) / 1000) * state.rate;
}

/// Restarts the local clock at `position`, running at `rate`.
function setClock(position, rate = 1) {
  state.position = position;
  state.anchor = performance.now();
  state.rate = rate;
}

/// Hard re-sync: the clock jumps to `position` and drift history is forgotten.
function snapClock(position) {
  setClock(position, 1);
  state.driftWindow = [];
}

/// Mini Player › Display info: artist, album, or "artist — album".
function formatMeta(track) {
  const artist = (track.artist || "").trim();
  const album = (track.album || "").trim();
  const mode = IS_FULLSCREEN
    ? state.settings?.lockscreen?.show_album === false ? "artist" : "artist_album"
    : state.settings?.miniplayer?.meta_display || "artist_album";
  if (mode === "artist") return artist || album || tr("ไม่ทราบศิลปิน", "Unknown artist");
  if (mode === "album") return album || artist || tr("ไม่ทราบศิลปิน", "Unknown artist");
  if (artist && album) return `${artist} — ${album}`;
  return artist || album || tr("ไม่ทราบศิลปิน", "Unknown artist");
}

const tr = (th, en) => (state.settings?.language === "th" ? th : en);

/* ── artwork / palette ───────────────────────────────────── */

function clearMotionVideo() {
  artworkVideoEl.pause();
  artworkVideoEl.removeAttribute("src");
  artworkVideoEl.load();
  artworkVideoEl.hidden = true;
  motionPillEl.hidden = true;
}

function setMotionVideo(url) {
  if (!url) {
    clearMotionVideo();
    return;
  }
  if (artworkVideoEl.getAttribute("src") !== url) {
    artworkVideoEl.src = url;
    artworkVideoEl.load();
  }
  artworkVideoEl.hidden = false;
  motionPillEl.hidden = false;
  if (!artworkCovered()) {
    artworkVideoEl.play().catch(() => {});
  }
}

/// Only the classic card hides its cover behind the lyrics; every other design
/// keeps the cover on screen beside them.
function artworkCovered() {
  return !IS_FULLSCREEN && state.style === "classic" && state.lyricsVisible;
}

/// The classic card is tall, so it takes the 3:4 clip; every other design
/// shows a square cover.
function applyMotionVideo() {
  const result = state.artworkResult;
  if (!result) return;
  // Mini Player › Animated artwork: off, the square clip only, or full (the
  // tall clip too). Fullscreen follows its own "use animated artwork".
  const mode = IS_FULLSCREEN
    ? state.settings?.lockscreen?.animated_artwork === false ? "off" : "art"
    : state.settings?.miniplayer?.animation || "full";
  if (mode === "off") {
    clearMotionVideo();
    return;
  }
  if (mode === "art") {
    if (result.animation_url) setMotionVideo(result.animation_url);
    else clearMotionVideo();
    return;
  }
  const tall = !IS_FULLSCREEN && state.style === "classic";
  const url = tall
    ? result.animation_tall_url || result.animation_url
    : result.animation_url || result.animation_tall_url;
  if (url) setMotionVideo(url);
}

async function loadEnhancedArtwork(track) {
  if (!track || !track.title) return;
  const key = `${track.title}|${track.artist}|${track.album}`.toLowerCase();
  if (key === state.artworkKey) return;
  state.artworkKey = key;
  state.artworkResult = null;
  clearMotionVideo();

  try {
    const result = await invoke("get_artwork", {
      title: track.title,
      artist: track.artist || "",
      album: track.album || "",
    });
    if (state.artworkKey !== key || !result) return;

    if (result.artwork_url) {
      setArtwork(result.artwork_url);
    }
    state.artworkResult = result;
    applyMotionVideo();
  } catch (error) {
    console.warn("Enhanced artwork lookup failed:", error);
  }
}

function setArtwork(dataUrl) {
  if (!dataUrl) {
    artworkEl.hidden = true;
    blurredBgEl.hidden = true;
    lyricsThumbEl.hidden = true;
    barCoverImg.hidden = true;
    artPlaceholder.hidden = false;
    lyricsThumbPlaceholder.hidden = false;
    barCoverPlaceholder.hidden = false;
    resetPalette();
    return;
  }

  if (artworkEl.src !== dataUrl) {
    artworkEl.src = dataUrl;
    blurredBgEl.src = dataUrl;
    lyricsThumbEl.src = dataUrl;
    barCoverImg.src = dataUrl;
  }
  barCoverImg.hidden = false;
  barCoverPlaceholder.hidden = true;
  artworkEl.hidden = false;
  blurredBgEl.hidden = false;
  lyricsThumbEl.hidden = false;
  artPlaceholder.hidden = true;
  lyricsThumbPlaceholder.hidden = true;
  extractPalette(dataUrl);
}

function resetPalette() {
  state.artworkColor = "";
  const root = document.documentElement.style;
  root.setProperty("--accent", "96, 165, 250");
  root.setProperty("--bg-mid", "28, 37, 48");
  root.setProperty("--bg-end", "17, 23, 31");
  root.setProperty("--tint", "34, 46, 60");
}

function extractPalette(dataUrl) {
  if (dataUrl === state.artworkColor) return;
  state.artworkColor = dataUrl;

  const image = new Image();
  image.crossOrigin = "anonymous";
  image.onload = () => {
    try {
      const canvas = document.createElement("canvas");
      canvas.width = 24;
      canvas.height = 24;
      const context = canvas.getContext("2d", { willReadFrequently: true });
      context.drawImage(image, 0, 0, 24, 24);
      const pixels = context.getImageData(0, 0, 24, 24).data;

      let r = 0, g = 0, b = 0, count = 0;
      let vr = 0, vg = 0, vb = 0, vWeight = 0;

      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i + 3] < 128) continue;
        const pr = pixels[i];
        const pg = pixels[i + 1];
        const pb = pixels[i + 2];
        r += pr;
        g += pg;
        b += pb;
        count += 1;

        const max = Math.max(pr, pg, pb);
        const min = Math.min(pr, pg, pb);
        const sat = max === 0 ? 0 : (max - min) / max;
        const luma = (0.299 * pr + 0.587 * pg + 0.114 * pb) / 255;
        if (sat > 0.22 && luma > 0.15 && luma < 0.88) {
          const w = sat * sat;
          vr += pr * w;
          vg += pg * w;
          vb += pb * w;
          vWeight += w;
        }
      }
      if (!count) return;
      r /= count;
      g /= count;
      b /= count;

      // Dark muted tones for the card base and bottom scrim tint
      const bgMid = [
        Math.round(clamp(r * 0.28 + 16, 18, 62)),
        Math.round(clamp(g * 0.28 + 18, 20, 66)),
        Math.round(clamp(b * 0.28 + 22, 24, 74)),
      ];
      const bgEnd = [
        Math.round(clamp(bgMid[0] * 0.62, 10, 38)),
        Math.round(clamp(bgMid[1] * 0.62, 12, 40)),
        Math.round(clamp(bgMid[2] * 0.62, 14, 46)),
      ];
      const tint = [
        Math.round(clamp(r * 0.36 + 14, 20, 76)),
        Math.round(clamp(g * 0.36 + 16, 22, 80)),
        Math.round(clamp(b * 0.36 + 20, 26, 88)),
      ];

      // Accent for "✓ Scrobbled" and active lyrics icon (readable on dark)
      let ar, ag, ab;
      if (vWeight > 0.5) {
        ar = vr / vWeight;
        ag = vg / vWeight;
        ab = vb / vWeight;
        const max = Math.max(ar, ag, ab, 1);
        const lift = max < 180 ? 195 / max : 1.08;
        ar = clamp(ar * lift, 70, 255);
        ag = clamp(ag * lift, 70, 255);
        ab = clamp(ab * lift, 70, 255);
      } else {
        ar = 96;
        ag = 165;
        ab = 250;
      }

      const root = document.documentElement.style;
      root.setProperty("--accent", `${Math.round(ar)}, ${Math.round(ag)}, ${Math.round(ab)}`);
      root.setProperty("--bg-mid", bgMid.join(", "));
      root.setProperty("--bg-end", bgEnd.join(", "));
      root.setProperty("--tint", tint.join(", "));
    } catch {
      /* keep current palette if image cannot be sampled */
    }
  };
  image.src = dataUrl;
}

/* ── now playing ─────────────────────────────────────────── */

function applyTrack(track) {
  const key = `${track.title}|${track.artist}|${track.album}`.toLowerCase();
  const changed = key !== state.trackKey;

  state.track = track;
  state.trackKey = key;
  state.duration = track.duration || 0;
  snapClock(track.position || 0);
  state.playing = !!track.playing;

  const title = track.title || "Unknown track";
  const meta = formatMeta(track);

  document.body.classList.remove("idle");
  clearTimeout(state.idleCloseTimer);
  titleEl.textContent = title;
  artistEl.textContent = meta;
  lyricsTitleEl.textContent = title;
  lyricsArtistEl.textContent = meta;

  const source = (track.source || "").trim();
  sourceEl.textContent = source || "—";
  sourcePillEl.hidden = !source;

  if (changed) {
    setArtwork(track.artwork);
    state.activeIndex = -1;
    lyricsInner.style.transform = "translateY(0)";
    loadEnhancedArtwork(track);
    loadLyrics(track);
  } else if (artworkEl.hidden && track.artwork) {
    setArtwork(track.artwork);
  }
  updatePlayIcon();
  applyStatus(state.status);
}

function showIdle() {
  state.track = null;
  state.trackKey = "";
  state.artworkKey = "";
  state.lyricsKey = "";
  state.lyrics = [];
  state.lineEls = [];
  state.activeIndex = -1;
  snapClock(0);
  state.duration = 0;
  state.playing = false;

  document.body.classList.add("idle");
  setHasLyrics(false);
  if (state.style === "compact" && state.artExpanded) setArtExpanded(false);
  // Fullscreen closes once playback has really gone away. A player reports
  // nothing for a moment while it changes track, so wait before closing.
  if (IS_FULLSCREEN) {
    clearTimeout(state.idleCloseTimer);
    state.idleCloseTimer = setTimeout(() => invoke("toggle_fullscreen"), 3000);
  }
  titleEl.textContent = tr("ยังไม่ได้เล่นเพลง", "Nothing playing");
  artistEl.textContent = tr("เปิดเพลงใน Spotify, เบราว์เซอร์ หรือแอปใดก็ได้", "Start something in Spotify, a browser, or any player");
  lyricsTitleEl.textContent = tr("ยังไม่ได้เล่นเพลง", "Nothing playing");
  lyricsArtistEl.textContent = tr("เริ่มเล่นเพลง", "Start playing music");
  sourcePillEl.hidden = true;
  clearMotionVideo();
  setArtwork(null);
  updatePlayIcon();
  renderLyricsMessage("Lyrics appear here when a track plays.");
  providerEl.textContent = "";
  fillEl.style.width = "0%";
  elapsedEl.textContent = "0:00";
  totalEl.textContent = "0:00";
  scrobbleEl.textContent = "";
  scrobbleEl.classList.remove("scrobbled");
}

function updatePlayIcon() {
  playIcon.innerHTML = state.playing ? PAUSE_ICON : PLAY_ICON;
}

/* ── lyrics ──────────────────────────────────────────────── */

function renderLyricsMessage(message) {
  lyricsInner.innerHTML = "";
  const div = document.createElement("div");
  div.className = "lyrics-message";
  div.textContent = message;
  lyricsInner.appendChild(div);
  state.lineEls = [];
}

async function loadLyrics(track) {
  if (!track || !track.title) return;
  const key = `${track.title}|${track.artist}|${track.album}`.toLowerCase();
  if (key === state.lyricsKey) return;
  state.lyricsKey = key;
  state.lyrics = [];
  state.lineEls = [];
  state.activeIndex = -1;
  renderLyricsMessage("Looking for lyrics…");
  state.lyricsLoading = true;
  setHasLyrics(true);

  try {
    const result = await invoke("get_lyrics", {
      artist: track.artist,
      title: track.title,
      album: track.album,
      duration: track.duration || 0,
    });

    if (state.lyricsKey !== key) return;
    state.lyricsLoading = false;

    state.lyricsProvider = result.provider || "";
    state.leadingSilence = Number(result.leading_silence) || 0;
    state.offset = (state.offsetMs || 0) / 1000;
    providerEl.textContent = state.lyricsProvider;

    const rawLines = result.lines || [];
    setHasLyrics(rawLines.length > 0);
    if (result.instrumental && !rawLines.length) {
      renderLyricsMessage("Instrumental");
      return;
    }
    if (!rawLines.length) {
      renderLyricsMessage("No synced lyrics for this track.");
      return;
    }

    state.lyrics = buildDisplayedLyrics(rawLines);
    buildLyrics();
  } catch (error) {
    if (state.lyricsKey === key) {
      state.lyricsLoading = false;
      setHasLyrics(false);
      renderLyricsMessage(`Could not load lyrics. ${error}`);
    }
  }
}

function buildDisplayedLyrics(lines) {
  const out = [];
  if (lines.length && lines[0].time > INTERLUDE_GAP) {
    out.push({ time: 0, end: lines[0].time, text: "• • •", interlude: true, segments: [] });
  }
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    out.push(line);
    if (line.end != null && i + 1 < lines.length && lines[i + 1].time - line.end > INTERLUDE_GAP) {
      out.push({ time: line.end, end: lines[i + 1].time, text: "• • •", interlude: true, segments: [] });
    }
  }
  return out;
}

function buildLyrics() {
  lyricsInner.innerHTML = "";
  state.lineEls = [];
  state.activeIndex = -1;
  state.targetIndex = -1;
  state.lingeringKey = "";

  for (const line of state.lyrics) {
    const div = document.createElement("div");
    div.className = "line";

    if (line.interlude) {
      div.classList.add("interlude");
      const wrap = document.createElement("div");
      wrap.className = "interlude-dots";
      for (let i = 0; i < 3; i += 1) {
        const dot = document.createElement("span");
        dot.className = "interlude-dot";
        wrap.appendChild(dot);
      }
      div.appendChild(wrap);
    } else if (!line.text || !line.text.trim()) {
      div.classList.add("empty");
    } else if (line.segments && line.segments.length > 0) {
      const mainRow = document.createElement("div");
      mainRow.className = "main-vocals";
      for (const segment of line.segments) {
        const span = document.createElement("span");
        span.className = "seg";
        span.textContent = segment.text;
        span.dataset.start = segment.start;
        span.dataset.end = segment.end;
        if (segment.end - segment.start >= HELD_NOTE_SECONDS) {
          span.dataset.heldStart = segment.start;
          span.dataset.heldEnd = segment.end;
        }
        mainRow.appendChild(span);
      }
      div.appendChild(mainRow);
    } else {
      div.classList.add("plain-line");
      div.textContent = line.text;
    }

    if (line.background && line.background.length > 0) {
      const bgRow = document.createElement("div");
      bgRow.className = "bg-vocals";
      for (const segment of line.background) {
        const span = document.createElement("span");
        span.className = "seg";
        span.textContent = segment.text;
        span.dataset.start = segment.start;
        span.dataset.end = segment.end;
        if (segment.end - segment.start >= HELD_NOTE_SECONDS) {
          span.dataset.heldStart = segment.start;
          span.dataset.heldEnd = segment.end;
        }
        bgRow.appendChild(span);
      }
      div.appendChild(bgRow);
    } else if (line.background_text) {
      const bgRow = document.createElement("div");
      bgRow.className = "bg-vocals";
      bgRow.textContent = line.background_text;
      div.appendChild(bgRow);
    }

    lyricsInner.appendChild(div);
    state.lineEls.push(div);
  }

  if (state.lyricsProvider) {
    const footer = document.createElement("div");
    footer.className = "lyrics-provider-line";
    footer.textContent = `Lyrics from ${state.lyricsProvider}`;
    lyricsInner.appendChild(footer);
  }

  updateLyrics(currentPosition(), true);
}

function lineEffectiveEnd(line) {
  let end = line.end || 0;
  if (line.segments && line.segments.length) {
    end = Math.max(end, line.segments[line.segments.length - 1].end || 0);
  }
  if (line.background && line.background.length) {
    end = Math.max(end, line.background[line.background.length - 1].end || 0);
  }
  return end;
}

function findLastStartedIndex(time) {
  let idx = 0;
  for (let i = 0; i < state.lyrics.length; i += 1) {
    if (state.lyrics[i].time <= time) idx = i;
    else break;
  }
  return idx;
}

function heldSwell(start, end, time) {
  const into = time - start;
  if (into <= 0) return 0;
  const x = time < end ? into / 0.6 : 1 - (time - end) / 0.5;
  const t = clamp(x, 0, 1);
  return t * t * (3 - 2 * t);
}

function animateKaraokeLine(element, time) {
  const lift = REDUCE_MOTION ? 0 : 1.5;
  for (const span of element.querySelectorAll(".seg")) {
    const start = Number(span.dataset.start);
    const end = Number(span.dataset.end);
    const sung = clamp((time - start) / Math.max(end - start, 0.01), 0, 1);

    // Soft-edged horizontal wipe through the word (mirrors SungWordRenderer)
    const feather = 14;
    const edge = sung * (100 + feather);
    const p1 = clamp(edge - feather, 0, 100);
    const p2 = clamp(edge, 0, 100);
    span.style.setProperty("--p1", `${p1.toFixed(1)}%`);
    span.style.setProperty("--p2", `${p2.toFixed(1)}%`);

    if (lift > 0) {
      const heldStart = span.dataset.heldStart != null ? Number(span.dataset.heldStart) : null;
      const heldEnd = span.dataset.heldEnd != null ? Number(span.dataset.heldEnd) : null;
      const swell = heldStart != null ? heldSwell(heldStart, heldEnd, time) : 0;

      if (swell > 0) {
        const rise = lift + 3.5 * swell;
        const scale = 1 + 0.08 * swell;
        span.style.transform = `translateY(${(-rise).toFixed(2)}px) scale(${scale.toFixed(3)})`;
        const blur = 8 + 8 * swell;
        const glowAlpha = (0.75 * swell).toFixed(3);
        span.style.filter = `drop-shadow(0 0 ${blur.toFixed(1)}px rgba(255, 255, 255, ${glowAlpha}))`;
      } else {
        const rise = lift * sung * sung * (3 - 2 * sung);
        span.style.transform = rise > 0.01 ? `translateY(${(-rise).toFixed(2)}px)` : "";
        if (sung > 0 && sung < 1) {
          const glowAlpha = (0.35 * Math.sin(sung * Math.PI)).toFixed(3);
          span.style.filter = `drop-shadow(0 0 6px rgba(255, 255, 255, ${glowAlpha}))`;
        } else {
          span.style.filter = "";
        }
      }
    }
  }
}

function animateInterlude(element, line, time) {
  const wrap = element.querySelector(".interlude-dots");
  if (!wrap) return;
  const end = line.end != null ? line.end : line.time + 1;
  const progress = clamp((time - line.time) / Math.max(end - line.time, 0.01), 0, 1);
  const exit = clamp((end - time) / 0.45, 0, 1);
  const breathe = REDUCE_MOTION ? 1 : 1 + 0.08 * Math.sin((time * Math.PI * 2) / 2.4);
  const scale = breathe * exit * exit;

  wrap.style.transform = `scale(${scale.toFixed(3)})`;
  wrap.style.opacity = exit.toFixed(3);

  const dots = wrap.querySelectorAll(".interlude-dot");
  dots.forEach((dot, i) => {
    const lit = clamp(progress * 3 - i, 0, 1);
    dot.style.background = `rgba(255, 255, 255, ${(0.3 + 0.7 * lit).toFixed(3)})`;
  });
}

function updateLyrics(position, force = false) {
  if (!state.lyrics.length) return;

  const sourceLead = state.track?.source === "Apple Music" ? APPLE_MUSIC_WIN_LYRICS_LEAD : 0;
  const time = position + state.offset + state.leadingSilence + sourceLead;
  const current = findLastStartedIndex(time);
  const target = findLastStartedIndex(time + SCROLL_LEAD);

  const lingering = [];
  for (let i = Math.max(0, current - 3); i < current; i += 1) {
    if (lineEffectiveEnd(state.lyrics[i]) > time) {
      lingering.push(i);
    }
  }
  const lingeringKey = lingering.join(",");

  if (current !== state.activeIndex || lingeringKey !== state.lingeringKey || force) {
    state.activeIndex = current;
    state.lingeringKey = lingeringKey;
    state.lineEls.forEach((element, index) => {
      const isCurrent = index === current;
      const isLingering = lingering.includes(index);
      const dist = Math.abs(index - current);
      element.classList.toggle("active", isCurrent);
      element.classList.toggle("lingering", isLingering);
      element.classList.toggle("near", !isCurrent && !isLingering && dist <= 2);
      if (!isCurrent && !isLingering) {
        for (const span of element.querySelectorAll(".seg")) {
          span.style.transform = "";
          span.style.filter = "";
        }
      }
    });
  }

  if (target !== state.targetIndex || force) {
    state.targetIndex = target;
    const element = state.lineEls[target];
    if (element) {
      if (force) lyricsInner.classList.add("instant");
      const anchorY = lyricsEl.clientHeight * lyricsAnchor();
      const scrollY = Math.max(0, element.offsetTop - anchorY);
      lyricsInner.style.transform = `translateY(${-scrollY}px)`;
      if (force) {
        void lyricsInner.offsetHeight;
        lyricsInner.classList.remove("instant");
      }
    }
  }

  // Per-frame animation for the active line and any lingering overlapping lines
  const sungIndices = [...lingering, current];
  for (const idx of sungIndices) {
    const line = state.lyrics[idx];
    const element = state.lineEls[idx];
    if (!line || !element) continue;
    if (line.interlude) {
      animateInterlude(element, line, time);
    } else if (
      (line.segments && line.segments.length > 0) ||
      (line.background && line.background.length > 0)
    ) {
      animateKaraokeLine(element, time);
    }
  }
}

/// Where the current line parks, as a fraction of the lyrics area's height.
/// The classic card reads from the top; the side panels and fullscreen keep
/// the line nearer the middle, as the macOS views do.
function lyricsAnchor() {
  if (IS_FULLSCREEN) return 0.36;
  if (state.style === "card") return 0.4;
  if (state.style === "compact") return 0.3;
  return 0.14;
}

/* ── transport ───────────────────────────────────────────── */

async function playerAction(action) {
  try {
    await invoke("player_action", { action });
  } catch (error) {
    console.warn("Player action failed:", error);
  }
}

/// Manual re-sync: the next position from the player (≤ 400 ms away) is taken
/// as-is, whatever the drift.
function resyncLyrics() {
  state.resyncPending = true;
  state.driftWindow = [];
  resyncBtn.classList.remove("spinning");
  void resyncBtn.offsetWidth;
  resyncBtn.classList.add("spinning");
}

async function seekTo(seconds) {
  const duration = state.duration || state.track?.duration || 0;
  const target = clamp(seconds, 0, duration || seconds);
  snapClock(target);
  try {
    await invoke("seek", { seconds: target });
  } catch (error) {
    console.warn("Seek failed:", error);
  }
}

function updateProgress() {
  const position = currentPosition();
  const duration = state.duration || 0;
  const fraction = duration > 0 ? clamp(position / duration, 0, 1) : 0;
  fillEl.style.width = `${fraction * 100}%`;
  elapsedEl.textContent = formatTime(position);
  totalEl.textContent =
    state.style === "compact" && !IS_FULLSCREEN
      ? `-${formatTime(Math.max(0, duration - position))}`
      : formatTime(duration);
}

/* ── lyrics toggle state ─────────────────────────────────── */

async function setLyricsVisible(visible) {
  state.lyricsVisible = visible;
  for (const btn of [lyricsBtn, sideLyricsBtn, fsLyricsBtn]) {
    btn.classList.toggle("active", visible);
    btn.setAttribute("aria-pressed", String(visible));
  }

  if (IS_FULLSCREEN) {
    document.body.classList.toggle("expanded", visible);
    invoke("set_fullscreen_lyrics", { visible }).catch(() => {});
  } else {
    invoke("set_lyrics_visible", { visible }).catch((error) =>
      console.warn("Could not save lyrics state:", error),
    );
    // The window grows before its panel opens and shrinks after it closes, so
    // the panel never draws outside the window.
    if (visible) {
      await resizeToLayout();
      if (state.lyricsVisible) document.body.classList.add("expanded");
    } else {
      document.body.classList.remove("expanded");
      setTimeout(() => {
        if (!state.lyricsVisible) resizeToLayout();
      }, state.style === "classic" ? 0 : PANEL_MS);
    }
  }

  if (artworkCovered()) {
    artworkVideoEl.pause();
  } else if (!artworkVideoEl.hidden) {
    artworkVideoEl.play().catch(() => {});
  }
  if (visible) requestAnimationFrame(() => updateLyrics(currentPosition(), true));
}

function toggleLyrics() {
  setLyricsVisible(!state.lyricsVisible);
}

/* ── player designs & window size ────────────────────────── */

const STYLE_ICONS = {
  // Card → shrink to the glass bar.
  card: '<path d="M4 9h16M4 15h16M12 3v4l-2-2M12 7l2-2M12 21v-4l-2 2M12 17l2 2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>',
  // Glass bar → grow to the artwork card.
  compact: '<rect x="4" y="4" width="16" height="16" rx="3" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M12 7v10M9 10l3-3 3 3M9 14l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>',
};

function layoutSize() {
  switch (state.style) {
    case "card":
      return [CARD_SIZE + (state.lyricsVisible ? CARD_LYRICS_WIDTH : 0), CARD_SIZE];
    case "compact":
      return [
        BAR_WIDTH + (state.artExpanded ? BAR_ART_GROWTH : 0),
        BAR_HEIGHT + (state.lyricsVisible ? BAR_LYRICS_HEIGHT : 0),
      ];
    default:
      return CLASSIC_SIZE;
  }
}

async function resizeToLayout() {
  if (IS_FULLSCREEN || IS_POPOVER || !tauri) return;
  const [width, height] = layoutSize();
  try {
    const grewLeft = await invoke("resize_main", { width, height });
    document.body.classList.toggle("grew-left", !!grewLeft);
  } catch (error) {
    console.warn("Could not resize the player:", error);
  }
}

function applyStyle(style) {
  if (IS_POPOVER) style = "classic";
  if (!["classic", "card", "compact"].includes(style)) style = "classic";
  const changed = style !== state.style;
  state.style = style;
  state.artExpanded = false;
  document.body.classList.remove("style-classic", "style-card", "style-compact", "art-expanded");
  document.body.classList.add(IS_FULLSCREEN ? "view-fullscreen" : `style-${style}`);

  const next = style === "card" ? "compact" : "card";
  styleIcon.innerHTML = STYLE_ICONS[style] || "";
  styleBtn.title = next === "compact" ? "Shrink to glass bar" : "Expand to artwork card";

  if (IS_FULLSCREEN) return;
  if (changed || !document.body.dataset.sized) {
    document.body.dataset.sized = "1";
    resizeToLayout();
  }
  applyMotionVideo();
  updateAudioCapture();
  requestAnimationFrame(() => updateLyrics(currentPosition(), true));
}

async function setArtExpanded(expanded) {
  if (state.style !== "compact" || expanded === state.artExpanded) return;
  state.artExpanded = expanded;
  if (expanded) {
    await resizeToLayout();
    if (state.artExpanded) document.body.classList.add("art-expanded");
  } else {
    document.body.classList.remove("art-expanded");
    setTimeout(() => {
      if (!state.artExpanded) resizeToLayout();
    }, PANEL_MS);
  }
}

function setHasLyrics(has) {
  document.body.classList.toggle("has-lyrics", has);
  fsLyricsBtn.hidden = !has;
}

/* ── settings that shape the player ──────────────────────── */

function applyPlayerSettings(settings) {
  if (!settings) return;
  const previous = state.settings;
  state.settings = settings;
  const mp = settings.miniplayer || {};
  const ls = settings.lockscreen || {};
  const body = document.body;

  // Classic › Artwork style: centered artwork card, or full-bleed.
  body.classList.toggle("art-centered", !IS_FULLSCREEN && mp.artwork_style === "classic");

  // A click on the artwork can't also drag the window, so when clicking
  // opens fullscreen the cover stops being a drag handle.
  const clickOpens = !IS_FULLSCREEN && !!mp.animation_fullscreen;
  body.classList.toggle("art-opens-fullscreen", clickOpens);
  for (const el of [artStageEl, artworkEl, artworkVideoEl, artPlaceholder]) {
    if (clickOpens) el.removeAttribute("data-tauri-drag-region");
    else el.setAttribute("data-tauri-drag-region", "");
  }

  if (IS_FULLSCREEN) {
    const root = document.documentElement.style;
    root.setProperty("--fs-blur", `${Math.round(((ls.background_blur ?? 60) / 100) * 140)}px`);
    root.setProperty("--fs-pad", `${ls.padding ?? 32}px`);
    root.setProperty("--clock-size", `${ls.clock_size || 96}px`);
    body.classList.toggle("fs-no-progress", ls.show_progress === false);
    body.classList.toggle("fs-clock-on", ls.clock !== false);
    updateClock();
  }

  const animationChanged =
    !previous ||
    previous.miniplayer?.animation !== mp.animation ||
    previous.lockscreen?.animated_artwork !== ls.animated_artwork;
  if (animationChanged) applyMotionVideo();
  if (state.track) {
    artistEl.textContent = formatMeta(state.track);
    lyricsArtistEl.textContent = formatMeta(state.track);
  } else if (previous) {
    showIdle();
  }
}

/* ── fullscreen clock (Lock Screen › Clock) ─────────────── */

function updateClock() {
  if (!IS_FULLSCREEN) return;
  const ls = state.settings?.lockscreen || {};
  const locale = state.settings?.language === "en" ? "en-US" : "th-TH";
  const now = new Date();
  let time;
  if (ls.clock_format === "24h") {
    time = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  } else if (ls.clock_format === "12h") {
    time = `${now.getHours() % 12 || 12}:${String(now.getMinutes()).padStart(2, "0")}`;
  } else {
    time = now.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  }
  const style = ls.clock_date_style || "full";
  const date =
    style === "off"
      ? ""
      : now.toLocaleDateString(locale, style === "short"
          ? { weekday: "short", day: "numeric", month: "short" }
          : { weekday: "long", day: "numeric", month: "long" });
  $("fsTime").textContent = time;
  $("fsDate").textContent = date;
  $("fsDate").hidden = !date;
}

/* ── Edit Track Info ─────────────────────────────────────── */

const editOverlay = $("editOverlay");

function openEdit() {
  if (!state.track || IS_FULLSCREEN) return;
  $("editTrack").value = state.track.title || "";
  $("editArtist").value = state.track.artist || "";
  $("editAlbum").value = state.track.album || "";
  $("editTitle").textContent = tr("แก้ข้อมูลเพลง", "Edit Track Info");
  $("editCancel").textContent = tr("ยกเลิก", "Cancel");
  $("editSave").textContent = tr("บันทึก", "Save");
  const raw = state.track.raw || state.track;
  $("editNote").textContent = tr(
    `ค่าเหล่านี้จะใช้ทุกครั้งที่เล่น "${raw.artist} — ${raw.title}"`,
    `These values will apply every time "${raw.artist} — ${raw.title}" plays`,
  );
  for (const label of editOverlay.querySelectorAll("[data-i18n]")) {
    const key = label.dataset.i18n;
    label.textContent = { track: tr("เพลง", "Track"), artist: tr("ศิลปิน", "Artist"), album: tr("อัลบั้ม", "Album") }[key];
  }
  updateEditSave();
  editOverlay.hidden = false;
  $("editTrack").focus();
}

function closeEdit() {
  editOverlay.hidden = true;
}

function updateEditSave() {
  $("editSave").disabled = !$("editTrack").value.trim() || !$("editArtist").value.trim();
}

editOverlay.addEventListener("input", updateEditSave);
$("editCancel").addEventListener("click", closeEdit);
editOverlay.addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    await invoke("edit_current_track", {
      title: $("editTrack").value,
      artist: $("editArtist").value,
      album: $("editAlbum").value,
    });
    closeEdit();
  } catch (error) {
    $("editNote").textContent = String(error);
  }
});

/* ── waveform (glass bar) ────────────────────────────────── */

let audioActive = null;

/// System audio is captured only while the glass bar is on screen.
function updateAudioCapture() {
  // Only the desktop player owns this switch; the popover and fullscreen
  // windows switching it off would silence the glass bar's waveform.
  if (WINDOW_LABEL !== "main") return;
  const active = !IS_FULLSCREEN && state.style === "compact" && !document.hidden;
  if (active === audioActive) return;
  audioActive = active;
  invoke("set_audio_active", { active }).catch(() => {});
  if (!active) renderWave([]);
}

function renderWave(bands) {
  waveBarEls.forEach((bar, i) => {
    const v = state.playing ? clamp(Number(bands[i * 2]) || 0, 0, 1) : 0;
    bar.style.height = `${(4 + v * 12).toFixed(1)}px`;
  });
}

/* ── status ──────────────────────────────────────────────── */

function applyStatus(status) {
  if (!status) return;
  state.status = status;

  if (!state.track || !status.enabled || !status.connected) {
    scrobbleEl.textContent = "";
    scrobbleEl.classList.remove("scrobbled");
    return;
  }

  if (status.scrobbled) {
    scrobbleEl.textContent = "✓ Scrobbled";
    scrobbleEl.classList.add("scrobbled");
  } else if (state.duration > 0 && state.duration <= 30) {
    scrobbleEl.textContent = "Track too short";
    scrobbleEl.classList.remove("scrobbled");
  } else {
    scrobbleEl.textContent = `Scrobble · ${Math.round(status.percent || 0)}%`;
    scrobbleEl.classList.remove("scrobbled");
  }
}

/* ── source switcher ─────────────────────────────────────── */

function closeSourceMenu() {
  state.sourceMenuOpen = false;
  sourcePopover.hidden = true;
  sourceBtn.setAttribute("aria-expanded", "false");
}

async function openSourceMenu() {
  state.sourceMenuOpen = true;
  sourcePopover.hidden = false;
  sourceBtn.setAttribute("aria-expanded", "true");
  await refreshSourceList();
}

function toggleSourceMenu(event) {
  if (event) event.stopPropagation();
  if (state.sourceMenuOpen) closeSourceMenu();
  else openSourceMenu();
}

function renderSourceList(snapshot) {
  sourceList.innerHTML = "";
  const isAuto = !snapshot || snapshot.auto;
  state.pinnedSource = !isAuto;
  sourceBtn.classList.toggle("active", !isAuto);

  const autoBtn = document.createElement("button");
  autoBtn.type = "button";
  autoBtn.className = `source-item${isAuto ? " selected" : ""}`;
  autoBtn.setAttribute("role", "menuitemradio");
  autoBtn.setAttribute("aria-checked", String(isAuto));
  autoBtn.innerHTML = `
    <div class="source-item-body">
      <div class="source-item-name">Auto</div>
      <div class="source-item-detail">Follow Windows active player</div>
    </div>
    <span class="source-item-check">${isAuto ? "✓" : ""}</span>
  `;
  autoBtn.addEventListener("click", () => chooseSource(null));
  sourceList.appendChild(autoBtn);

  const items = snapshot?.items || [];
  if (!items.length) {
    const empty = document.createElement("div");
    empty.className = "source-empty";
    empty.textContent = "No active media players detected.";
    sourceList.appendChild(empty);
    return;
  }

  for (const item of items) {
    const selected = !isAuto && snapshot.selected_source_id?.toLowerCase() === item.source_id.toLowerCase();
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `source-item${selected ? " selected" : ""}`;
    btn.setAttribute("role", "menuitemradio");
    btn.setAttribute("aria-checked", String(selected));

    const body = document.createElement("div");
    body.className = "source-item-body";

    const name = document.createElement("div");
    name.className = "source-item-name";
    name.textContent = item.name;

    const detail = document.createElement("div");
    detail.className = "source-item-detail";
    if (item.title) {
      const icon = item.playing ? "▶" : "⏸";
      detail.textContent = item.artist
        ? `${icon} ${item.title} — ${item.artist}`
        : `${icon} ${item.title}`;
    } else {
      detail.textContent = "Not playing";
    }

    body.appendChild(name);
    body.appendChild(detail);

    const check = document.createElement("span");
    check.className = "source-item-check";
    check.textContent = selected || (isAuto && item.active) ? "✓" : "";
    if (isAuto && item.active) check.style.opacity = "0.55";

    btn.appendChild(body);
    btn.appendChild(check);
    btn.addEventListener("click", () => chooseSource(item.source_id));
    sourceList.appendChild(btn);
  }
}

async function refreshSourceList() {
  try {
    const snapshot = await invoke("get_sources");
    renderSourceList(snapshot);
  } catch (error) {
    console.warn("Could not list sources:", error);
  }
}

async function chooseSource(sourceId) {
  try {
    const snapshot = await invoke("select_source", { sourceId });
    renderSourceList(snapshot);
  } catch (error) {
    console.warn("Could not select source:", error);
  }
  closeSourceMenu();
}

/* ── wiring ──────────────────────────────────────────────── */

$("prevBtn").addEventListener("click", () => playerAction("previous"));
$("nextBtn").addEventListener("click", () => playerAction("next"));
$("playBtn").addEventListener("click", () => playerAction("playpause"));
lyricsBtn.addEventListener("click", toggleLyrics);
sideLyricsBtn.addEventListener("click", toggleLyrics);
fsLyricsBtn.addEventListener("click", toggleLyrics);
styleBtn.addEventListener("click", () =>
  invoke("set_desktop_style", { style: state.style === "card" ? "compact" : "card" }),
);
barCoverEl.addEventListener("click", () => {
  if (state.track) setArtExpanded(true);
});
collapseArtBtn.addEventListener("click", () => setArtExpanded(false));
$("fullscreenBtn").addEventListener("click", () => invoke("toggle_fullscreen"));
$("editBtn").addEventListener("click", openEdit);
artStageEl.addEventListener("click", (event) => {
  if (event.target.closest("button")) return;
  if (!IS_FULLSCREEN && state.settings?.miniplayer?.animation_fullscreen && state.track) {
    invoke("toggle_fullscreen");
  }
});
$("fsCloseBtn").addEventListener("click", () => invoke("toggle_fullscreen"));
document.addEventListener("visibilitychange", updateAudioCapture);
sourceBtn.addEventListener("click", toggleSourceMenu);
sourcePillEl.addEventListener("click", toggleSourceMenu);
$("hideBtn").addEventListener("click", () => invoke("hide_window", { label: WINDOW_LABEL }));
$("settingsBtn").addEventListener("click", () => invoke("open_settings"));
$("quitBtn").addEventListener("click", () => invoke("quit_app"));
resyncBtn.addEventListener("click", resyncLyrics);
resyncBtn.addEventListener("animationend", () => resyncBtn.classList.remove("spinning"));

document.addEventListener("click", (event) => {
  if (
    state.sourceMenuOpen &&
    !sourcePopover.contains(event.target) &&
    !sourceBtn.contains(event.target) &&
    !sourcePillEl.contains(event.target)
  ) {
    closeSourceMenu();
  }
});

barEl.addEventListener("pointerdown", (event) => {
  const rect = barEl.getBoundingClientRect();
  const fraction = clamp((event.clientX - rect.left) / rect.width, 0, 1);
  const duration = state.duration || 0;
  if (duration > 0) seekTo(fraction * duration);
});

document.addEventListener("keydown", (event) => {
  if (!editOverlay.hidden) {
    if (event.key === "Escape") closeEdit();
    return;
  }
  if (event.target instanceof HTMLInputElement) return;
  switch (event.key) {
    case " ":
      event.preventDefault();
      playerAction("playpause");
      break;
    case "ArrowRight":
      seekTo(currentPosition() + 5);
      break;
    case "ArrowLeft":
      seekTo(currentPosition() - 5);
      break;
    case "l":
    case "L":
      toggleLyrics();
      break;
    case "r":
    case "R":
      resyncLyrics();
      break;
    case "f":
    case "F":
      invoke("toggle_fullscreen");
      break;
    case "e":
    case "E":
      event.preventDefault();
      openEdit();
      break;
    case "Escape":
      if (state.sourceMenuOpen) closeSourceMenu();
      else if (IS_FULLSCREEN) invoke("toggle_fullscreen");
      else invoke("hide_window", { label: WINDOW_LABEL });
      break;
    default:
      break;
  }
});

// The webview's default menu (Back, Reload, Save as, Inspect) does not belong
// in a now-playing widget.
document.addEventListener("contextmenu", (event) => event.preventDefault());

async function start() {
  const settings = await invoke("get_settings").catch(() => null);
  state.style = "";
  applyPlayerSettings(settings);
  applyStyle(settings?.ui?.desktop_style || "classic");
  if (settings) {
    state.lyricsVisible = IS_FULLSCREEN
      ? settings.ui?.fullscreen_lyrics ?? true
      : !!settings.ui?.show_lyrics;
    state.offsetMs = settings.lyrics?.offset_ms || 0;
    if (state.lyricsVisible) {
      if (!IS_FULLSCREEN) await resizeToLayout();
      document.body.classList.add("expanded");
    }
    for (const btn of [lyricsBtn, sideLyricsBtn, fsLyricsBtn]) {
      btn.classList.toggle("active", state.lyricsVisible);
      btn.setAttribute("aria-pressed", String(state.lyricsVisible));
    }
  }

  const track = await invoke("get_now_playing").catch(() => null);
  if (track && track.title) applyTrack(track);
  else showIdle();

  const status = await invoke("get_status").catch(() => null);
  applyStatus(status);

  await listen("now-playing", (event) => {
    if (event.payload) applyTrack(event.payload);
    else showIdle();
  });

  await listen("playback", (event) => {
    const payload = event.payload;
    if (!payload) return;
    const nextPlaying = !!payload.playing;
    const ipcDelay =
      nextPlaying && payload.emitted_at_ms
        ? clamp((Date.now() - payload.emitted_at_ms) / 1000, 0, 1)
        : 0;
    const nextPos = (payload.position || 0) + ipcDelay;
    const nextDur = payload.duration || state.duration || 0;
    const curPos = currentPosition();
    const drift = nextPos - curPos;

    if (
      nextPlaying !== state.playing ||
      nextDur !== state.duration ||
      !nextPlaying ||
      state.resyncPending ||
      Math.abs(drift) > SNAP_DRIFT
    ) {
      // Play/pause, a new duration, a seek or a manual re-sync — snap.
      state.resyncPending = false;
      snapClock(nextPos);
    } else {
      // Small drift: slew the clock instead of stepping it, so lyrics never
      // jump backward over a line. Behind → run faster at once. Ahead → run
      // slower, but only once every recent sample agrees (a single low sample
      // is SMTC's integer-second jitter, not drift).
      const window = state.driftWindow;
      window.push(drift);
      if (window.length > DRIFT_WINDOW) window.shift();
      let correction = 0;
      if (drift > BEHIND_TOLERANCE) {
        correction = drift;
      } else if (window.length === DRIFT_WINDOW) {
        const leastAhead = Math.max(...window);
        if (leastAhead < -AHEAD_TOLERANCE) correction = leastAhead;
      }
      setClock(curPos, clamp(1 + correction, 0.6, 1.4));
    }

    state.duration = nextDur;
    state.playing = nextPlaying;
    updatePlayIcon();
  });

  await listen("status", (event) => applyStatus(event.payload));
  await listen("desktop-style", (event) => {
    if (!IS_FULLSCREEN && !IS_POPOVER) applyStyle(String(event.payload || "classic"));
  });
  await listen("audio-levels", (event) => renderWave(event.payload || []));
  await listen("settings-changed", (event) => applyPlayerSettings(event.payload));
  if (IS_FULLSCREEN) setInterval(updateClock, 1000);
  await listen("toggle-lyrics", () => toggleLyrics());
  await listen("lyrics-refresh", (event) => {
    state.offsetMs = Number(event.payload) || 0;
    state.offset = state.offsetMs / 1000;
    if (state.track) {
      state.lyricsKey = "";
      loadLyrics(state.track);
    }
  });

  function frame() {
    updateProgress();
    updateLyrics(currentPosition());
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
}

/* ── demo mode (opening index.html in a browser) ─────────── */

let demoStarted = false;

function demoInvoke(cmd) {
  if (cmd === "get_settings") {
    return Promise.resolve({
      ui: {
        show_lyrics: new URLSearchParams(location.search).has("lyrics"),
        always_on_top: true,
        desktop_style: new URLSearchParams(location.search).get("style") || "classic",
      },
      lyrics: { offset_ms: 0 },
    });
  }
  if (cmd === "get_now_playing") {
    return Promise.resolve(demoTrack());
  }
  if (cmd === "get_status") {
    return Promise.resolve({
      percent: 100,
      scrobbled: true,
      connected: true,
      enabled: true,
      username: "demo",
    });
  }
  if (cmd === "get_lyrics") {
    return Promise.resolve(demoLyrics());
  }
  if (cmd === "set_lyrics_visible") return Promise.resolve();
  if (cmd === "player_action" && !demoStarted) {
    demoStarted = true;
    setTimeout(() => {
      window.__demoTick = setInterval(() => {
        state.position += 1;
      }, 1000);
    }, 200);
  }
  return Promise.resolve(null);
}

function demoTrack() {
  return {
    title: "Storm Is...",
    artist: "TOMORROW X TOGETHER",
    album: "PERFECT",
    duration: 196,
    position: 175,
    playing: true,
    source: "Spotify",
    artwork: null,
  };
}

function demoLyrics() {
  return {
    provider: "LRCLIB",
    instrumental: false,
    lines: [
      { time: 60, end: 64, text: "Waiting in a car", segments: [] },
      {
        time: 64,
        end: 69,
        text: "Waiting for a ride in the dark",
        segments: [
          { text: "Waiting ", start: 64, end: 65.2 },
          { text: "for ", start: 65.2, end: 66 },
          { text: "a ", start: 66, end: 66.3 },
          { text: "ride ", start: 66.3, end: 67.2 },
          { text: "in ", start: 67.2, end: 67.7 },
          { text: "the ", start: 67.7, end: 68.1 },
          { text: "dark", start: 68.1, end: 69 },
        ],
      },
      { time: 69, end: 74, text: "The city grows", segments: [] },
      { time: 74, end: 79, text: "Looking down at the lights", segments: [] },
    ],
  };
}

start();

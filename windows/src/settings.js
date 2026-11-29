/* Musique settings — one pane per macOS settings tab. Every control saves
 * the moment it changes, as the macOS settings window does. */

const tauri = window.__TAURI__;
const invoke = tauri.core.invoke;
const listen = tauri.event.listen;
const $ = (id) => document.getElementById(id);

let current = {};
let lastfmPoll = null;

/* ── strings ─────────────────────────────────────────────── */

const STRINGS = {
  general: ["ทั่วไป", "General"],
  generalSub: ["ตั้งค่าทั่วไปของแอป", "General app settings"],
  launchAtLogin: ["เปิดอัตโนมัติเมื่อเข้าสู่ระบบ", "Launch at login"],
  showInTaskbar: ["แสดงใน Taskbar", "Show in taskbar"],
  startMinimized: ["เริ่มแบบซ่อนไว้ใน tray", "Start hidden in the tray"],
  language: ["ภาษา", "Language"],
  about: ["เกี่ยวกับ", "About"],
  version: ["เวอร์ชัน", "Version"],
  autoCheck: ["ตรวจสอบอัปเดตอัตโนมัติ", "Check for updates automatically"],
  updates: ["อัปเดต", "Updates"],
  releaseNotes: ["บันทึกประจำรุ่น", "Release Notes"],
  checkNow: ["ตรวจสอบตอนนี้", "Check Now"],
  checking: ["กำลังตรวจสอบ…", "Checking…"],
  upToDate: ["เป็นเวอร์ชันล่าสุดแล้ว", "Musique is up to date"],
  noWindowsBuild: ["{v} ยังไม่มีตัวติดตั้งสำหรับ Windows", "{v} has no Windows installer yet"],
  available: ["มีเวอร์ชัน {v}", "Version {v} is available"],
  install: ["ติดตั้ง {v}", "Install {v}"],
  downloading: ["กำลังดาวน์โหลด… {p}", "Downloading… {p}"],
  sources: ["แหล่งเพลง", "Music Sources"],
  sourcesSub: ["เลือกแอปเล่นเพลงที่ Musique จะติดตาม", "Choose which players Musique follows"],
  otherPlayers: ["เครื่องเล่นอื่น ๆ", "Other players"],
  otherPlayersHelp: ["เบราว์เซอร์, Media Player, VLC, TIDAL …", "Browsers, Media Player, VLC, TIDAL …"],
  otherShort: ["อื่น ๆ", "Other"],
  webScrobblerHelp: [
    "เพลงจากเบราว์เซอร์ (YouTube ฯลฯ) ผ่านส่วนขยาย web-scrobbler",
    "Browser playback (YouTube etc.) via the web-scrobbler extension",
  ],
  copy: ["คัดลอก", "Copy"],
  copied: ["คัดลอกแล้ว", "Copied"],
  connect: ["เชื่อมต่อ", "Connect"],
  webScrobblerFoot: [
    "กด เชื่อมต่อ แล้วกดยอมรับในหน้าเว็บ หรือวาง URL ใน web-scrobbler › Options › Webhook เอง ปุ่มควบคุมการเล่นใช้กับแท็บเบราว์เซอร์ไม่ได้",
    "Press Connect and accept on the page, or paste the URL into web-scrobbler › Options › Webhook yourself. Playback controls don't reach browser tabs.",
  ],
  priority: ["ลำดับความสำคัญ", "Priority when both play"],
  sourcesFoot: [
    "ถ้าหลายแอปเล่นพร้อมกัน Musique จะตามแอปที่เพิ่งเริ่มเล่นก่อน แล้วจึงดูลำดับนี้",
    "When several play at once, Musique follows the one that started most recently, then this order.",
  ],
  lastfmTitle: ["เชื่อมต่อ Last.fm", "Connect Last.fm"],
  lastfmSub: ["ส่ง now-playing และ scrobble เพลงไปยัง Last.fm", "Send now-playing and scrobble tracks to Last.fm"],
  connectedAs: ["เชื่อมต่อเป็น {u}", "Connected as {u}"],
  notConnected: ["ยังไม่ได้เชื่อมต่อ", "Not connected"],
  disconnect: ["ยกเลิกการเชื่อมต่อ", "Disconnect"],
  enableScrobbling: ["เปิด Scrobbling", "Enable Scrobbling"],
  scrobbleFrom: ["Scrobble ไป Last.fm จากแหล่ง", "Scrobble to Last.fm from sources"],
  scrobbleWebHelp: [
    "ปิดไว้ถ้าส่วนขยาย scrobble เองอยู่แล้ว ไม่งั้นจะนับซ้ำ",
    "Leave off if the extension already scrobbles, or plays count twice",
  ],
  getApiKey: ["รับ API key ฟรี →", "Get a free API key →"],
  connectTitle: ["เชื่อมต่อ", "Connect"],
  connectLastfm: ["เชื่อมต่อกับ Last.fm", "Connect with Last.fm"],
  waitingApproval: ["รอการอนุมัติ…", "Waiting for approval…"],
  connectedTo: ["เชื่อมต่อ Last.fm เป็น {u} แล้ว", "Connected to Last.fm as {u}"],
  timedOut: ["หมดเวลา — ลองใหม่", "Timed out — try again"],
  needKeys: ["ใส่ API key และ shared secret ก่อน", "Add your API key and shared secret first"],
  cancel: ["ยกเลิก", "Cancel"],
  scrobbleRules: ["กฎการ Scrobble", "Scrobble Rules"],
  scrobbleRulesSub: ["เกณฑ์ตัดสินว่าเพลงไหนควร scrobble", "Criteria to decide whether a track should be scrobbled"],
  playedThrough: ["เล่นไปแล้ว", "Played through"],
  minLength: ["ความยาวเพลงขั้นต่ำ", "Minimum track length"],
  seconds: ["วินาที", "seconds"],
  minutes: ["นาที", "minutes"],
  scrobbleFoot: [
    "มาตรฐาน Last.fm: 50% หรือ 4 นาที (อย่างไหนถึงก่อน) และเพลงต้องยาวอย่างน้อย 30 วินาที",
    "Last.fm standard: 50% or 4 minutes (whichever comes first) and track must be at least 30 seconds",
  ],
  notifications: ["การแจ้งเตือน", "Notifications"],
  notificationsSub: ["การแจ้งเตือนของ Windows เมื่อมีกิจกรรมการฟัง", "Windows notifications on listening activity"],
  notifEnable: ["เปิดการแจ้งเตือน", "Enable notifications"],
  notifOnPlay: ["เมื่อเริ่มเล่นเพลง", "When a track starts playing"],
  notifOnScrobble: ["เมื่อ Scrobble สำเร็จ", "When scrobble succeeds"],
  notifTest: ["ทดสอบการแจ้งเตือน", "Test notification"],
  send: ["ส่ง", "Send"],
  notifFoot: [
    "ถ้าไม่เห็นการแจ้งเตือน ให้เปิดใน Windows Settings › System › Notifications",
    "If nothing shows up, allow notifications in Windows Settings › System › Notifications.",
  ],
  webhooksSub: ["POST JSON ไปยัง endpoint ของคุณเมื่อมี event", "POST JSON to your endpoint on events"],
  webhookEnable: ["เปิดใช้งาน Webhooks", "Enable Webhooks"],
  heartbeatHelp: ["ส่งสถานะซ้ำทุก ๆ กี่วินาที (0 = ปิด)", "Re-send the current state every N seconds (0 = off)"],
  webhookFoot: [
    "Payload ตรงกับ Music-Scrobbler — eventName: nowplaying / paused / scrobble",
    "Payload format matches Music-Scrobbler — eventName: nowplaying / paused / scrobble",
  ],
  destinations: ["URL ปลายทาง", "Destination URLs"],
  noUrls: ["ยังไม่มี URL", "No URLs yet"],
  badUrl: ["URL ไม่ถูกต้อง", "That isn't a valid URL"],
  dupUrl: ["มี URL นี้แล้ว", "That URL is already in the list"],
  add: ["เพิ่ม", "Add"],
  tray: ["Tray", "Tray"],
  traySub: [
    "แสดงเพลงที่กำลังเล่นบน taskbar แบบ menu bar ของ macOS",
    "Show what's playing on the taskbar, like the macOS menu bar item",
  ],
  trayStyle: ["รูปแบบ", "Style"],
  styleTooltip: ["ข้อความตอนชี้ไอคอน", "Hover text only"],
  styleText: ["ข้อความ", "Text"],
  trayPosition: ["ตำแหน่งบน taskbar", "Position on the taskbar"],
  trayPositionHelp: [
    "อัตโนมัติ = ซ้ายสุด ถ้าไอคอนไม่ได้ชิดซ้ายและไม่ได้เปิด Widgets",
    "Auto = the left end, unless icons are left-aligned or Widgets is on",
  ],
  posAuto: ["อัตโนมัติ", "Auto"],
  posLeft: ["ซ้ายสุด", "Left"],
  posTray: ["ข้าง tray", "Next to tray"],
  trayContent: ["ข้อมูลที่แสดง", "What it shows"],
  footTooltip: [
    "ตัวอย่าง: ♪ ▶ ชื่อเพลง — ศิลปิน แสดงเมื่อชี้เมาส์ที่ไอคอน Musique ใน tray",
    "Example: ♪ ▶ Track — Artist, shown when you hover the Musique tray icon",
  ],
  footText: [
    "ตัวอย่าง: ♪ ▶ ชื่อเพลง — ศิลปิน บน taskbar คลิกเพื่อเปิด/ซ่อน player คลิก ▶ เพื่อเล่น/หยุด",
    "Example: ♪ ▶ Track — Artist on the taskbar. Click to show or hide the player, click ▶ to play or pause",
  ],
  footIsland: [
    "แสดง artwork + ปุ่มเล่น + คลื่นเสียงบน taskbar คลิกเพื่อเปิด/ซ่อน player",
    "Shows artwork + play icon + audio wave on the taskbar. Click to show or hide the player",
  ],
  showIcon: ["แสดงไอคอน ♪", "Show icon ♪"],
  showState: ["แสดงสถานะการเล่น (▶ / ❙❙)", "Show playback state (▶ / ❙❙)"],
  showTrack: ["แสดงชื่อเพลง", "Show track name"],
  showArtist: ["แสดงศิลปิน", "Show artist"],
  maxLength: ["ความยาวสูงสุด", "Max length"],
  characters: ["ตัวอักษร", "characters"],
  preview: ["ตัวอย่าง", "Preview"],
  appearance: ["รูปลักษณ์", "Appearance"],
  miniplayerSub: ["ปรับหน้าตา mini player", "Customize the mini player"],
  playerStyle: ["รูปแบบ player", "Player style"],
  styleClassic: ["Classic — การ์ดแนวตั้ง", "Classic — tall card"],
  styleCard: ["การ์ดปก — ปกสี่เหลี่ยม เนื้อเพลงด้านข้าง", "Artwork card — square cover, lyrics beside it"],
  styleCompact: ["แถบกระจก — กะทัดรัด มี waveform", "Glass bar — compact, with live waveform"],
  artworkStyle: ["รูปแบบ Artwork (Classic)", "Artwork style (Classic)"],
  artClassic: ["Classic — artwork ตรงกลาง", "Classic — centered artwork"],
  artFullbleed: ["Immersive — เต็มขอบ", "Immersive — full-bleed"],
  metaDisplay: ["ข้อมูลที่แสดง", "Display info"],
  metaArtist: ["ศิลปิน", "Artist"],
  metaAlbum: ["อัลบั้ม", "Album"],
  metaArtistAlbum: ["ศิลปิน — อัลบั้ม", "Artist — Album"],
  animatedArtwork: ["Animated artwork", "Animated artwork"],
  animOff: ["ปิด", "Off"],
  animArt: ["เฉพาะปก", "Artwork only"],
  animFull: ["เต็ม", "Full"],
  animFullscreen: ["กดที่ปกเพื่อเปิดเต็มจอ", "Click the artwork to open fullscreen"],
  windowLevel: ["ตำแหน่งหน้าต่าง", "Window level"],
  levelFloating: ["ลอยเหนือทุกหน้าต่าง", "Above all windows"],
  levelNormal: ["ปกติ", "Normal"],
  levelDesktop: ["ติด desktop", "On desktop"],
  openWithLyrics: ["เปิดพร้อมเนื้อเพลง", "Open with lyrics"],
  lyricsTitle: ["เนื้อเพลง Apple Music", "Apple Music lyrics"],
  lyricsSub: ["เนื้อเพลงแบบทีละคำ ถ้าไม่มีจะใช้ LRCLIB", "Word-by-word lyrics; falls back to LRCLIB"],
  lyricsOffset: ["เลื่อนเวลาเนื้อเพลง", "Lyrics offset"],
  tokenHelp1: ["เข้าสู่ระบบที่", "Sign in at"],
  tokenHelp2: [
    " แล้วเปิด DevTools → Application → Cookies → คัดลอก media-user-token",
    ", open DevTools → Application → Cookies → copy media-user-token.",
  ],
  lockscreen: ["หน้าจอพัก", "Lock Screen"],
  lockscreenSub: [
    "แสดงเพลงที่กำลังเล่นเต็มจอเมื่อไม่ได้ใช้เครื่อง",
    "Show now-playing full screen while the PC sits idle",
  ],
  lockscreenEnable: ["เปิดใช้งานหน้าจอพัก", "Enable idle-screen player"],
  idleAfter: ["แสดงเมื่อไม่ได้ใช้งาน", "Show after idle for"],
  lockscreenFoot: [
    "Windows ไม่ให้แอปวาดทับหน้าล็อก Musique จึงเปิด player เต็มจอเมื่อไม่มีการใช้เมาส์และคีย์บอร์ดตามเวลาที่ตั้ง และปิดเองเมื่อกลับมาใช้งาน ตัวเลือกด้านล่างใช้กับหน้าจอเต็มทุกครั้ง",
    "Windows doesn't let apps draw over its lock screen, so Musique opens the fullscreen player after this much mouse and keyboard idle time, and closes it when you're back. The options below apply to the fullscreen player everywhere.",
  ],
  display: ["การแสดงผล", "Display"],
  showAlbum: ["แสดงชื่ออัลบั้ม", "Show album name"],
  showProgress: ["แสดงแถบความคืบหน้า", "Show progress bar"],
  useAnimated: ["ใช้ animated artwork (ถ้ามี)", "Use animated artwork (if available)"],
  bgBlur: ["ความเบลอพื้นหลัง", "Background blur"],
  displayOn: ["จอที่แสดง", "Display on"],
  mainOnly: ["จอหลักเท่านั้น", "Main display only"],
  allDisplays: ["ทุกจอ", "All displays"],
  clock: ["นาฬิกา", "Clock"],
  clockShow: ["แสดงนาฬิกาบน artwork เต็มจอ", "Show clock over fullscreen artwork"],
  timeFormat: ["รูปแบบเวลา", "Time format"],
  system: ["ตามระบบ", "System"],
  clockSize: ["ขนาดตัวเลข", "Clock size"],
  date: ["วันที่", "Date"],
  dateFull: ["เต็ม", "Full"],
  dateShort: ["ย่อ", "Short"],
  dateOff: ["ปิด", "Off"],
  editRulesSub: ["แก้ metadata อัตโนมัติก่อน scrobble / webhook", "Auto-edit metadata before scrobble / webhook"],
  import: ["นำเข้า…", "Import…"],
  export: ["ส่งออก…", "Export…"],
  exported: ["บันทึกไว้ที่ {p}", "Saved to {p}"],
  imported: ["นำเข้า {n} กฎ", "Imported {n} rules"],
  noRules: ["ยังไม่มีกฎ", "No rules yet"],
  matchCriteria: ["เงื่อนไขการจับคู่", "Match criteria"],
  artistRequired: ["ศิลปิน (จำเป็น)", "Artist (required)"],
  trackOptional: ["เพลง (ไม่บังคับ)", "Track (optional)"],
  albumOptional: ["อัลบั้ม (ไม่บังคับ)", "Album (optional)"],
  replacement: ["แทนที่ด้วย (เว้นว่าง = คงเดิม)", "Replacement (leave blank = keep original)"],
  newArtist: ["ศิลปินใหม่", "New Artist"],
  newTrack: ["ชื่อเพลงใหม่", "New Track"],
  newAlbum: ["อัลบั้มใหม่", "New Album"],
  addRule: ["เพิ่มกฎ", "Add Rule"],
  playHistory: ["ประวัติการฟัง", "Play History"],
  historyCounts: ["ทั้งหมด {t} รายการ · รอ scrobble {p}", "{t} total events · {p} pending scrobbles"],
  noHistory: ["ยังไม่มีประวัติ", "No history yet"],
  refresh: ["รีเฟรช", "Refresh"],
  time: ["เวลา", "Time"],
  event: ["Event", "Event"],
  trackCol: ["เพลง", "Track"],
  debugSub: [
    "HTTP endpoint ในเครื่องสำหรับดู snapshot, ข้อมูลดิบ, ระดับเสียง, settings และคิว scrobble",
    "Local HTTP endpoint for inspecting the player snapshot, raw data, audio bands, settings and pending scrobbles.",
  ],
  saved: ["บันทึกแล้ว", "Saved"],
  editRules: ["Edit Rules", "Edit Rules"],
  history: ["ประวัติ", "History"],
};

const lang = () => (current.language === "th" ? 0 : 1);
const t = (key, vars = {}) => {
  const pair = STRINGS[key];
  let text = pair ? pair[lang()] : key;
  for (const [k, v] of Object.entries(vars)) text = text.replace(`{${k}}`, v);
  return text;
};

function applyStrings() {
  document.documentElement.lang = current.language === "th" ? "th" : "en";
  for (const el of document.querySelectorAll("[data-i18n]")) {
    el.textContent = t(el.dataset.i18n);
  }
  renderNav();
}

/* ── navigation ──────────────────────────────────────────── */

const ICONS = {
  gear: '<path d="M12 15.2a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4Z" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M19.4 13.5a7.6 7.6 0 0 0 0-3l1.7-1.3-1.8-3.1-2 .8a7.7 7.7 0 0 0-2.6-1.5L14.4 3h-3.6l-.3 2.4A7.7 7.7 0 0 0 7.9 6.9l-2-.8-1.8 3.1 1.7 1.3a7.6 7.6 0 0 0 0 3l-1.7 1.3 1.8 3.1 2-.8a7.7 7.7 0 0 0 2.6 1.5l.3 2.4h3.6l.3-2.4a7.7 7.7 0 0 0 2.6-1.5l2 .8 1.8-3.1-1.7-1.3Z" fill="none" stroke="currentColor" stroke-width="2"/>',
  note: '<path d="M9 18V5l12-2v13" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="6" cy="18" r="3" fill="currentColor"/><circle cx="18" cy="16" r="3" fill="currentColor"/>',
  list: '<path d="M8 6h13M8 12h13M8 18h9" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/><circle cx="3.5" cy="6" r="1.6" fill="currentColor"/><circle cx="3.5" cy="12" r="1.6" fill="currentColor"/><circle cx="3.5" cy="18" r="1.6" fill="currentColor"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>',
  bell: '<path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4l2-2Z" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linejoin="round"/><path d="M10 20a2 2 0 0 0 4 0" stroke="currentColor" stroke-width="2.2" fill="none"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"/>',
  tray: '<rect x="3" y="4" width="18" height="16" rx="3" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M3 15h5l1.5 2h5L16 15h5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linejoin="round"/>',
  play: '<rect x="3" y="4" width="18" height="16" rx="3" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M10 9v6l5-3-5-3Z" fill="currentColor"/>',
  lock: '<rect x="2.5" y="4" width="19" height="13" rx="2" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M8 21h8M12 17v4" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>',
  pencil: '<path d="M4 20h4L19 9l-4-4L4 16v4Z" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linejoin="round"/>',
  clock: '<circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M12 7.5V12l3 2" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>',
  bug: '<rect x="7" y="7" width="10" height="13" rx="5" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M12 7V4M7 12H3M21 12h-4M7 17l-3 2M17 17l3 2M7 8 4 6M17 8l3-2" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>',
};

const TABS = [
  { id: "general", label: () => t("general"), icon: "gear", color: "#737a8c" },
  { id: "sources", label: () => t("sources"), icon: "note", color: "#1cba54" },
  { id: "lastfm", label: () => "Last.fm", icon: "list", color: "#d92e2e" },
  { id: "scrobble", label: () => "Scrobble", icon: "check", color: "#f59e0b" },
  { id: "notifications", label: () => t("notifications"), icon: "bell", color: "#ef4444" },
  { id: "webhooks", label: () => "Webhooks", icon: "link", color: "#a855f7" },
  { id: "menubar", label: () => "Tray", icon: "tray", color: "#3b82f6" },
  { id: "miniplayer", label: () => "Mini Player", icon: "play", color: "#ec4899" },
  { id: "lockscreen", label: () => t("lockscreen"), icon: "lock", color: "#6366f1" },
  { id: "editRules", label: () => "Edit Rules", icon: "pencil", color: "#14b8a6" },
  { id: "history", label: () => t("history"), icon: "clock", color: "#8c664d" },
  { id: "debug", label: () => "Debug", icon: "bug", color: "#4d8c73" },
];

let activeTab = localStorage.getItem("settingsTab") || "general";

function renderNav() {
  const nav = $("sidebar");
  nav.innerHTML = "";
  for (const tab of TABS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `nav-item${tab.id === activeTab ? " active" : ""}`;
    btn.innerHTML = `<span class="nav-icon" style="background:${tab.color}"><svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[tab.icon]}</svg></span><span></span>`;
    btn.lastChild.textContent = tab.label();
    btn.addEventListener("click", () => showTab(tab.id));
    nav.appendChild(btn);
  }
}

function showTab(id) {
  if (!TABS.some((tab) => tab.id === id)) id = "general";
  activeTab = id;
  localStorage.setItem("settingsTab", id);
  for (const pane of document.querySelectorAll(".pane")) {
    pane.classList.toggle("active", pane.dataset.tab === id);
  }
  renderNav();
  $("content").scrollTop = 0;
  if (id === "history") loadHistory();
  if (id === "editRules") loadRules();
}

/* ── generic bindings ────────────────────────────────────── */

const getPath = (obj, path) => path.split(".").reduce((o, k) => (o == null ? undefined : o[k]), obj);

function patchFor(path, value) {
  const keys = path.split(".");
  const patch = {};
  let node = patch;
  keys.slice(0, -1).forEach((k) => (node = node[k] = {}));
  node[keys[keys.length - 1]] = value;
  return patch;
}

let toastTimer = null;
function toast(message, isError = false) {
  const el = $("toast");
  el.textContent = String(message).replace(/^Error:\s*/, "");
  el.classList.toggle("error", isError);
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), isError ? 5000 : 1600);
}

async function save(patch, quiet = false) {
  try {
    current = await invoke("update_settings", { patch });
    render();
    if (!quiet) toast(t("saved"));
  } catch (error) {
    toast(error, true);
    render();
  }
}

const saveKey = (path, value) => save(patchFor(path, value));

function bindControls() {
  for (const el of document.querySelectorAll("input[data-key], select[data-key]")) {
    const path = el.dataset.key;
    if (el.type === "checkbox") {
      el.addEventListener("change", () => saveKey(path, el.checked));
    } else if (el.type === "range") {
      const out = document.querySelector(`output[data-for="${el.id}"]`);
      el.addEventListener("input", () => out && (out.textContent = el.value));
      el.addEventListener("change", () => saveKey(path, Number(el.value)));
    } else if ("number" in el.dataset) {
      el.addEventListener("change", () => {
        const min = Number(el.min);
        const max = Number(el.max);
        let value = Math.round(Number(el.value));
        if (!Number.isFinite(value)) value = Number(getPath(current, path)) || 0;
        value = Math.min(max, Math.max(min, value));
        el.value = value;
        saveKey(path, value);
      });
    } else if (el.tagName === "SELECT") {
      el.addEventListener("change", () => saveKey(path, el.value));
    } else {
      el.addEventListener("change", () => {
        let value = el.value.trim();
        if (path === "lyrics.storefront") value = value.toLowerCase() || "th";
        saveKey(path, value);
      });
    }
  }
  for (const seg of document.querySelectorAll(".segmented[data-key]")) {
    seg.addEventListener("click", (event) => {
      const btn = event.target.closest("button[data-value]");
      if (btn) saveKey(seg.dataset.key, btn.dataset.value);
    });
  }
}

function render() {
  applyStrings();
  for (const el of document.querySelectorAll("input[data-key], select[data-key]")) {
    if (el === document.activeElement && el.type !== "checkbox") continue;
    const value = getPath(current, el.dataset.key);
    if (el.type === "checkbox") el.checked = !!value;
    else el.value = value ?? "";
    if (el.type === "range") {
      const out = document.querySelector(`output[data-for="${el.id}"]`);
      if (out) out.textContent = el.value;
    }
  }
  for (const seg of document.querySelectorAll(".segmented[data-key]")) {
    const value = getPath(current, seg.dataset.key);
    for (const btn of seg.querySelectorAll("button")) {
      btn.classList.toggle("on", btn.dataset.value === value);
    }
  }
  for (const el of document.querySelectorAll("[data-show-if]")) {
    el.hidden = !getPath(current, el.dataset.showIf);
  }
  for (const el of document.querySelectorAll("[data-hide-if]")) {
    const [path, value] = el.dataset.hideIf.split("=");
    el.hidden = String(getPath(current, path)) === value;
  }
  for (const el of document.querySelectorAll("[data-enabled-if]")) {
    el.classList.toggle("disabled", !getPath(current, el.dataset.enabledIf));
  }
  const connected = !!current.lastfm?.session_key;
  for (const el of document.querySelectorAll("[data-show-if-connected]")) el.hidden = !connected;
  renderLastfm();
  renderWebhooks();
  renderTrayPreview();
  renderDebug();
  renderWebScrobbler();
}

/* ── General: version & updates ──────────────────────────── */

let updateOffer = null;

function renderUpdate(result) {
  const status = $("updateStatus");
  const install = $("installUpdateBtn");
  const notes = $("releaseNotesBtn");
  install.hidden = true;
  notes.hidden = true;
  if (!result) {
    status.textContent = "";
    return;
  }
  updateOffer = result;
  if (result.notes_url) notes.hidden = false;
  switch (result.status) {
    case "available":
      status.textContent = t("available", { v: result.latest });
      install.textContent = t("install", { v: result.latest });
      install.hidden = false;
      break;
    case "up_to_date":
      status.textContent = t("upToDate");
      notes.hidden = true;
      break;
    case "no_windows_build":
      status.textContent = t("noWindowsBuild", { v: result.latest });
      break;
    default:
      status.textContent = result.error || "Error";
  }
}

$("checkUpdateBtn").addEventListener("click", async () => {
  $("updateStatus").textContent = t("checking");
  $("checkUpdateBtn").disabled = true;
  try {
    renderUpdate(await invoke("check_for_updates"));
  } catch (error) {
    renderUpdate({ status: "error", error: String(error) });
  } finally {
    $("checkUpdateBtn").disabled = false;
  }
});

$("installUpdateBtn").addEventListener("click", async () => {
  $("installUpdateBtn").disabled = true;
  try {
    await invoke("install_update");
  } catch (error) {
    toast(error, true);
    $("installUpdateBtn").disabled = false;
  }
});

$("releaseNotesBtn").addEventListener("click", () => {
  if (updateOffer?.notes_url) invoke("open_external", { url: updateOffer.notes_url });
});

/* ── Sources: Web Scrobbler URLs ─────────────────────────── */

let webUrls = null;

async function renderWebScrobbler() {
  if (!current.sources?.web_scrobbler_enabled) return;
  try {
    webUrls = await invoke("web_scrobbler_urls");
    $("webhookUrl").textContent = webUrls.webhook_url;
    $("webhookUrl").title = webUrls.webhook_url;
  } catch {
    $("webhookUrl").textContent = "—";
  }
}

$("copyWebhookBtn").addEventListener("click", async () => {
  if (!webUrls) return;
  await navigator.clipboard.writeText(webUrls.webhook_url).catch(() => {});
  toast(t("copied"));
});

$("connectWebBtn").addEventListener("click", () => {
  if (webUrls) invoke("open_external", { url: webUrls.connect_url });
});

/* ── Last.fm ─────────────────────────────────────────────── */

function renderLastfm() {
  const lastfm = current.lastfm || {};
  const connected = !!lastfm.session_key;
  const badge = $("lastfmBadge");
  badge.textContent = connected ? t("connectedAs", { u: lastfm.username || "Last.fm" }) : t("notConnected");
  badge.classList.toggle("connected", connected);
  $("disconnectBtn").hidden = !connected;
  if (!lastfmPoll) {
    $("connectBtn").disabled = false;
    $("connectBtn").textContent = t("connectLastfm");
    $("cancelConnectBtn").hidden = true;
  }
}

function stopPolling(message) {
  clearInterval(lastfmPoll);
  lastfmPoll = null;
  $("connectStatus").textContent = message || "";
  renderLastfm();
}

$("connectBtn").addEventListener("click", async () => {
  // Keys typed a moment ago may not have saved yet.
  await save({ lastfm: { api_key: $("apiKey").value.trim(), api_secret: $("apiSecret").value.trim() } }, true);
  if (!current.lastfm?.api_key || !current.lastfm?.api_secret) {
    $("connectStatus").textContent = t("needKeys");
    return;
  }
  try {
    await invoke("lastfm_start_auth");
  } catch (error) {
    $("connectStatus").textContent = String(error);
    return;
  }
  $("connectBtn").disabled = true;
  $("connectBtn").textContent = t("waitingApproval");
  $("cancelConnectBtn").hidden = false;
  $("connectStatus").textContent = "";
  let tries = 0;
  // Last.fm has no callback for desktop apps: ask every 2.5 s, for 2 minutes.
  lastfmPoll = setInterval(async () => {
    tries += 1;
    try {
      const result = await invoke("lastfm_finish_auth");
      current = await invoke("get_settings");
      stopPolling(t("connectedTo", { u: result.username || "Last.fm" }));
      render();
    } catch {
      if (tries >= 48) stopPolling(t("timedOut"));
    }
  }, 2500);
});

$("cancelConnectBtn").addEventListener("click", () => stopPolling(""));

$("disconnectBtn").addEventListener("click", async () => {
  try {
    await invoke("lastfm_disconnect");
    current = await invoke("get_settings");
    render();
  } catch (error) {
    toast(error, true);
  }
});

$("apiLink").addEventListener("click", () =>
  invoke("open_external", { url: "https://www.last.fm/api/account/create" }),
);

$("appleMusicLink").addEventListener("click", () =>
  invoke("open_external", { url: "https://music.apple.com/" }),
);

/* ── Notifications ───────────────────────────────────────── */

$("testNotifBtn").addEventListener("click", () => invoke("test_notification"));

/* ── Webhooks ────────────────────────────────────────────── */

function removeButton(onClick) {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "remove-btn";
  btn.textContent = "−";
  btn.setAttribute("aria-label", "Remove");
  btn.addEventListener("click", onClick);
  return btn;
}

function emptyItem(text) {
  const li = document.createElement("li");
  li.className = "empty";
  li.textContent = text;
  return li;
}

function renderWebhooks() {
  const list = $("webhookList");
  const urls = current.webhook?.urls || [];
  list.innerHTML = "";
  if (!urls.length) list.appendChild(emptyItem(t("noUrls")));
  urls.forEach((url, i) => {
    const li = document.createElement("li");
    const body = document.createElement("div");
    body.className = "list-body";
    const main = document.createElement("div");
    main.className = "list-main url";
    main.style.maxWidth = "none";
    main.textContent = url;
    main.title = url;
    body.appendChild(main);
    li.appendChild(body);
    li.appendChild(removeButton(() => saveKey("webhook.urls", urls.filter((_, j) => j !== i))));
    list.appendChild(li);
  });
}

function addWebhook() {
  const input = $("webhookInput");
  const value = input.value.trim();
  if (!value) return;
  try {
    const url = new URL(value);
    if (!/^https?:$/.test(url.protocol)) throw new Error();
  } catch {
    toast(t("badUrl"), true);
    return;
  }
  const urls = current.webhook?.urls || [];
  if (urls.includes(value)) {
    toast(t("dupUrl"), true);
    return;
  }
  input.value = "";
  saveKey("webhook.urls", [...urls, value]);
}

$("addWebhookBtn").addEventListener("click", addWebhook);
$("webhookInput").addEventListener("keydown", (e) => e.key === "Enter" && addWebhook());

/* ── Tray preview (same rules as activity::tray_text) ────── */

function trayText(m, track) {
  const parts = [];
  if (m.show_icon) parts.push("♪");
  if (track) {
    if (m.show_state) parts.push(track.playing ? "▶" : "❙❙");
    const info = [];
    if (m.show_track) info.push(track.title);
    if (m.show_artist) info.push(track.artist);
    if (info.length) parts.push(info.join(" — "));
  } else if (!m.show_icon) {
    parts.push("Musique");
  }
  let label = parts.join(" ") || "♪ Musique";
  const max = Math.min(120, Math.max(8, m.max_length || 40));
  const chars = [...label];
  if (chars.length > max) label = chars.slice(0, max).join("") + "…";
  return label;
}

function renderTrayPreview() {
  const m = current.menubar || {};
  const foot = { tooltip: "footTooltip", text: "footText", dynamic_island: "footIsland" }[m.style] || "footIsland";
  $("trayStyleFoot").textContent = t(foot);
  $("trayPreview").textContent = trayText(m, { title: "Song title", artist: "Artist", playing: true });
}

/* ── Debug ───────────────────────────────────────────────── */

function debugUrl() {
  return `http://127.0.0.1:${current.debug?.server_port || 8765}/`;
}

function renderDebug() {
  $("debugUrl").textContent = debugUrl();
}

$("debugUrl").addEventListener("click", () => invoke("open_external", { url: debugUrl() }));

/* ── Edit Rules ──────────────────────────────────────────── */

async function loadRules() {
  try {
    renderRules(await invoke("rules_list"));
  } catch (error) {
    toast(error, true);
  }
}

function renderRules(rules) {
  const list = $("rulesList");
  list.innerHTML = "";
  $("exportRulesBtn").disabled = !rules.length;
  if (!rules.length) list.appendChild(emptyItem(t("noRules")));
  for (const rule of rules) {
    const li = document.createElement("li");
    const body = document.createElement("div");
    body.className = "list-body";
    const main = document.createElement("div");
    main.className = "list-main";
    main.textContent = [rule.artistMatch, rule.trackMatch, rule.albumMatch].filter(Boolean).join(" | ");
    const sub = document.createElement("div");
    sub.className = "list-sub";
    sub.textContent = `→ ${rule.artistTo || rule.artistMatch} | ${rule.trackTo || rule.trackMatch || "*"} | ${rule.albumTo || rule.albumMatch || "*"}`;
    body.append(main, sub);
    li.appendChild(body);
    li.appendChild(
      removeButton(async () => {
        try {
          renderRules(await invoke("rules_delete", { id: rule.id }));
        } catch (error) {
          toast(error, true);
        }
      }),
    );
    list.appendChild(li);
  }
}

const RULE_FIELDS = ["ruleArtist", "ruleTrack", "ruleAlbum", "ruleArtistTo", "ruleTrackTo", "ruleAlbumTo"];

$("ruleArtist").addEventListener("input", () => {
  $("addRuleBtn").disabled = !$("ruleArtist").value.trim();
});

$("addRuleBtn").addEventListener("click", async () => {
  const v = (id) => $(id).value.trim();
  try {
    const rules = await invoke("rules_add", {
      rule: {
        artistMatch: v("ruleArtist"),
        trackMatch: v("ruleTrack"),
        albumMatch: v("ruleAlbum"),
        artistTo: v("ruleArtistTo"),
        trackTo: v("ruleTrackTo"),
        albumTo: v("ruleAlbumTo"),
      },
    });
    RULE_FIELDS.forEach((id) => ($(id).value = ""));
    $("addRuleBtn").disabled = true;
    renderRules(rules);
  } catch (error) {
    toast(error, true);
  }
});

$("exportRulesBtn").addEventListener("click", async () => {
  try {
    const path = await invoke("rules_export");
    toast(t("exported", { p: path }));
  } catch (error) {
    toast(error, true);
  }
});

$("importRulesBtn").addEventListener("click", () => $("importRulesFile").click());
$("importRulesFile").addEventListener("change", async (event) => {
  const file = event.target.files?.[0];
  event.target.value = "";
  if (!file) return;
  try {
    const added = await invoke("rules_import", { text: await file.text() });
    toast(t("imported", { n: added }));
    loadRules();
  } catch (error) {
    toast(error, true);
  }
});

/* ── History ─────────────────────────────────────────────── */

function relativeTime(seconds) {
  const rtf = new Intl.RelativeTimeFormat(current.language === "th" ? "th" : "en", { numeric: "auto" });
  const diff = seconds - Date.now() / 1000;
  const units = [
    ["year", 31536000],
    ["month", 2592000],
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
    ["second", 1],
  ];
  for (const [unit, size] of units) {
    if (Math.abs(diff) >= size || unit === "second") return rtf.format(Math.round(diff / size), unit);
  }
  return "";
}

async function loadHistory() {
  try {
    const data = await invoke("history_recent", { limit: 200 });
    $("historyCounts").textContent = t("historyCounts", { t: data.total, p: data.pending });
    const body = $("historyBody");
    body.innerHTML = "";
    if (!data.events.length) {
      const tr = document.createElement("tr");
      const td = document.createElement("td");
      td.colSpan = 3;
      td.textContent = t("noHistory");
      tr.appendChild(td);
      body.appendChild(tr);
    }
    for (const e of data.events) {
      const tr = document.createElement("tr");
      const time = document.createElement("td");
      time.textContent = relativeTime(e.timestamp);
      time.title = new Date(e.timestamp * 1000).toLocaleString();
      const type = document.createElement("td");
      type.textContent = e.eventType;
      const track = document.createElement("td");
      track.textContent = e.trackName || "—";
      if (e.artistName || e.albumName) {
        const sub = document.createElement("div");
        sub.className = "sub";
        sub.textContent = [e.artistName, e.albumName].filter(Boolean).join(" — ");
        track.appendChild(sub);
      }
      tr.append(time, type, track);
      body.appendChild(tr);
    }
  } catch (error) {
    toast(error, true);
  }
}

$("refreshHistoryBtn").addEventListener("click", loadHistory);

/* ── start ───────────────────────────────────────────────── */

async function start() {
  current = await invoke("get_settings");
  bindControls();
  render();
  showTab(activeTab);

  invoke("get_app_info")
    .then((info) => ($("appVersion").textContent = info.version))
    .catch(() => {});

  listen("settings-changed", (event) => {
    current = event.payload || current;
    render();
  });
  listen("update-available", (event) => renderUpdate(event.payload));
  listen("update-progress", (event) => {
    const { downloaded, total } = event.payload || {};
    const p = total ? `${Math.round((downloaded / total) * 100)}%` : `${Math.round(downloaded / 1048576)} MB`;
    $("updateStatus").textContent = t("downloading", { p });
  });
  listen("desktop-style", (event) => {
    if (current.ui) current.ui.desktop_style = String(event.payload || "classic");
    render();
  });
  listen("rules-changed", () => activeTab === "editRules" && loadRules());
  listen("open-settings-tab", (event) => showTab(String(event.payload)));
  // Settings stays loaded while hidden; refresh what may have changed.
  window.addEventListener("focus", async () => {
    current = await invoke("get_settings").catch(() => current);
    render();
    if (activeTab === "history") loadHistory();
  });
}

start().catch((error) => toast(error, true));

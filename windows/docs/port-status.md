# Musique for Windows — Port Status

Last updated: 2026-11-28

สถานะการพอร์ต **Musique** (จาก macOS SwiftUI) มาเป็นแอป Windows ด้วย **Tauri v2** (Rust + vanilla HTML/CSS/JS บน WebView2)

---

## Completed

### 1. Core & System Integration
- **Tauri v2 app (`windows/src-tauri/`)**: ไม่ต้องใช้ Node build step โหลดไฟล์ frontend จาก `windows/src/` โดยตรง
- **Windows SMTC (`src/smtc.rs`)**:
  - อ่าน now-playing, artwork thumbnail, playback status และ timeline จากทุก player ที่รองรับ Windows SMTC (Apple Music, Spotify, Chrome, Edge, Firefox, Media Player, TIDAL, VLC ฯลฯ)
  - ควบคุม transport: Play/Pause, Previous, Next, Seek
  - คำนวณ live position จาก `Position + (now - LastUpdatedTime) × PlaybackRate` พร้อม `TimelineTracker` กันเวลากระโดดตอน Pause → Resume
  - แยก `"Artist — Album"` ที่แอป Apple Music for Windows ส่งรวมมาในช่อง `Artist` ออกเป็น `artist` และ `album` ตั้งแต่ต้นทาง
- **System Tray & Window (`src/main.rs`, `tauri.conf.json`)**:
  - Tray icon พร้อมเมนู Show Musique, Show / hide lyrics, Settings…, Quit Musique
  - ปิด default WebView2 right-click context menu ใน mini player
  - หน้าต่าง Settings แยกต่างหาก บันทึกลง `%APPDATA%\Musique\settings.json`
- **Source Switcher (`src/smtc.rs`, `src/main.rs`, `index.html`, `styles.css`, `main.js`)**:
  - อ่านทุก SMTC session ที่เปิดอยู่พร้อมกันผ่าน `GetSessions()` และสลับเลือกแอปได้จากปุ่มใน footer หรือกดที่ source pill
  - รองรับโหมด **Auto** (ตามแอปที่เล่นล่าสุด) หรือล็อกเฉพาะแอป (เช่น Apple Music / Spotify / Chrome) โดยปุ่มควบคุมและ seek สั่งงานไปยังแอปที่เลือกตรง ๆ

### 2. Immersive Mini Player UI
- การ์ดแนวตั้ง **`320 × 505`** frameless คงที่ (`index.html`, `styles.css`, `main.js`) ลากย้ายได้จากพื้นที่ปกด้านบน
- **Full-bleed Artwork** สูง 85% เฟดจางลงพื้นหลังที่ดึงโทนสีจากปกเพลง + dark scrim gradient
- Source pill แบบ frosted glass, ป้าย `Motion`, ชื่อเพลงตัวหนา, `ศิลปิน — อัลบั้ม`, แถบเวลาพร้อมสถานะ scrobble ตรงกลาง, ปุ่มควบคุมสีขาวล้วน และแถบ footer 4 ปุ่ม (Lyrics, Hide to tray, Settings, Quit)
- **โหมดเนื้อเพลง** สลับภายในกรอบ `320 × 505` เดิม (ย่อปกเป็น thumbnail `52 × 52` + พื้นหลังเบลอ)

### 3. Apple Music High-Res & Motion Artwork
- **Artwork Lookup (`src/artwork.rs`)**: ค้นหาผ่าน iTunes Search API + `apple-music-artwork.nopxx.site` พร้อม cache ใน `AppState`
- อัปเกรดปกความละเอียดสูง (`1000×1000`) และเล่น **Motion Artwork** แนวตั้ง 3:4 (`bestTall`) / สี่เหลี่ยม (`best`) แบบ `<video autoplay loop muted>` พร้อมแสดงป้าย **`Motion`** และหยุดวิดีโอชั่วคราวตอนเปิดโหมดเนื้อเพลง

### 4. Apple Music TTML Lyrics, LRCLIB Fallback & Animations
- **Apple Music TTML Client & Parser (`src/apple_lyrics.rs`)**:
  - ดึงและ cache `AMPWebPlay` JWT จาก `music.apple.com` อัตโนมัติ
  - ค้นหา Song ID จาก `amp-api.music.apple.com` + fallback `itunes.apple.com` พร้อม artist credit matcher (`IVE` ↔ `IVE & David Guetta`)
  - ดึง `syllable-lyrics` (รายพยางค์) → fallback `lyrics` (รายบรรทัด) ด้วย `media-user-token` และเก็บ disk cache ลง `%APPDATA%\Musique\TTML\` (FNV-1a key แบบเดียวกับ macOS)
  - TTML XML parser รองรับทั้งพยางค์หลัก, เสียงประสาน (`ttm:role="x-bg"`) และ `leadingSilence`
- **Lyrics Fallback (`src/lyrics.rs`)**: ลอง Apple Music TTML ก่อน หากไม่ได้แบบ word-timed จะเทียบกับ LRCLIB แล้วเลือกฝั่งที่มี word-timed (เหมือน `LyricsService.preferred` บน macOS)
- **Settings (`src/settings.rs`, `settings.html`, `settings.js`)**: เพิ่มหมวด **Apple Music Lyrics** (`media-user-token`, `Storefront`, `Lyrics offset (ms)`) ล้าง cache และรีโหลดเนื้อเพลงทันทีเมื่อกด Save
- **Lyrics Animations (`styles.css`, `main.js`)** พอร์ตจาก `AnimationFullscreenView.swift`:
  - Karaoke soft-edge wipe ผ่านตัวอักษร + ลอยขึ้น + เรืองแสงกลางพยางค์
  - Held-note swell (`>= 1.0s`) ขยาย 8% + ลอยสูงขึ้น + เรืองแสง
  - แถวเสียงประสาน (**Backing Vocals**) ใต้บรรทัดหลักพร้อม karaoke wipe ของตัวเอง
  - จุดพักดนตรี **Interlude Dots (`• • •`)** สว่างทีละจุด, หายใจเข้าออก และหดจางออกก่อนขึ้นท่อนถัดไป
  - เลื่อนล่วงหน้า `0.3s` จอดที่ตำแหน่ง `14%` จากด้านบน, รองรับบรรทัดซ้อน (`lingering`), และไล่ความจางตามระยะห่าง
- **Sync & Jitter Fixes**:
  - ชดเชย IPC delay (`emitted_at_ms`), `leadingSilence` จาก TTML และ `+1.5s` sync lead สำหรับ Apple Music for Windows (วัดจากเฟรมวิดีโอเทียบกับ Apple Music)
  - Monotonic playback clock guard เมิน backward jitter เล็ก ๆ จาก SMTC เพื่อไม่ให้เนื้อเพลงกระโดดย้อนกลับ

### 5. Last.fm Scrobbling
- Desktop auth flow (`lastfm.rs`, `scrobbler.rs`), now-playing update, scrobble ตาม threshold (ค่าเริ่มต้น 50% / ขั้นต่ำ 30 วิ) และ offline queue (`%APPDATA%\Musique\pending_scrobbles.json`) retry ทุก 5 นาที

---

## Verification

- `cargo test`: **52 / 52 passed**
- `cargo build`: ผ่าน (exit 0, ไม่มี warning)

---

## Remaining / Backlog (Not Yet Ported)

- [x] **Listening History (SQLite)** & **Edit Metadata Rules** (ปุ่มดินสอใน mini player / กด `E`) — `history.db` schema เดียวกับ macOS
- [x] **Source Switcher** (สลับหลาย SMTC session พร้อมกัน)
- [x] **Desktop Player โหมดอื่น ๆ** (Glass Bar + waveform จาก WASAPI loopback, Artwork Card, Fullscreen Mode) — เลือกใน Settings → Player style หรือเมนู tray; Fullscreen กด `F` / ปุ่มใน Classic / เมนู tray
- [x] **Launch at login** (HKCU Run key, เปิดแบบซ่อนใน tray)
- [x] **Notifications** (Windows toast) & **Webhooks** (payload แบบ Music-Scrobbler + heartbeat)
- [x] **Auto-update checker** (GitHub Releases — รอ release ที่มีไฟล์ `-setup.exe` สำหรับ Windows)
- [x] **Thai Localization (L10n)** — Settings, tray menu, ข้อความใน player
- [ ] **Release & Packaging**: อัปเดต `README.md` หลัก, ลบไฟล์ session ชั่วคราว `musique-port`, และ build `--release` / installer (`nsis`, `msi`)
- [x] **Settings ครบ 12 เมนูแบบ macOS**: ทั่วไป, แหล่งเพลง (+ Web Scrobbler receiver), Last.fm, Scrobble, การแจ้งเตือน, Webhooks, Tray (แทน menu bar — ข้อความ / Dynamic Island วางทับ taskbar หรือข้อความตอนชี้ไอคอน), Mini Player, หน้าจอพัก (แทน Lock Screen — player เต็มจอเมื่อไม่ได้ใช้เครื่อง + นาฬิกา), Edit Rules, ประวัติ, Debug server

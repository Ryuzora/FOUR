<p align="center">
  <img src="assets/four.png" width="96" height="96" alt="FOUR logo" />
</p>

# This is FOUR

**Ultra-light, keyboard-first smart launcher for Windows 11 — written in Rust.**

Built with native Win32, Direct2D, DirectWrite, DirectComposition, and Windows 11 Mica backdrop. Designed to consume **0 CPU cycles when hidden** and pop up in milliseconds.

---

## Features

- **Zero-idle-CPU architecture:** Event-driven `GetMessageW` loop, Windows EcoQoS (Efficiency Mode) enabled whenever hidden, zero background render loops, zero polling, low-power integrated GPU selection (won't wake discrete laptop GPUs).
- **Smart fuzzy app search:** Indexes both Start Menu (`.lnk`) and Microsoft Store / UWP apps (`FOLDERID_AppsFolder`), supports initials (`vsc` → Visual Studio Code), typo tolerance (`chorme` → Chrome), custom aliases, frecency, and learned query picks.
- **First-class shell execution:** `>` (cmd) and `>>` (PowerShell) run hidden with inline output inside FOUR (`Enter`) or open in Windows Terminal (`Shift+Enter`), plus `!>` / `!>>` / `! ` for elevated Administrator UAC execution.
- **Unified `/` commands:** Consistent slash commands with parameters, `Tab` autocomplete, and built-in `/help [topic]`.
- **Offline calculator & unit converter:** Powered by `fend-core` (`= 2^10`, `= 5 km to miles`, or auto-detected without `=`).
- **Instant file search (`/f`):** Queries voidtools Everything over IPC (supports both v1.4 and v1.5 / `1.5a`).
- **Windows 11 Media Control (`/m`, `/pp`, `/next`, `/prev`):** Control Spotify, YouTube, VLC, and any Windows media session with zero background subscriptions.
- **System Controls (toggle-by-default):** Volume (`/vol`), speaker & mic mute (`/mute`, `/mic`), laptop brightness (`/bright`), Wi-Fi & Bluetooth toggles (`/wifi`, `/bt`), power plan (`/power`), `/lock`, `/sleep`, `/restart`, `/shutdown`, `/signout`, `/emptybin`, and quick Windows Settings (`/settings`).
- **Smart image paste (`Ctrl+V`):** Paste screenshots or image files to get a thumbnail chip and run `/qr` (URL open, Wi-Fi password copy & one-click WLAN connect), `/lens` (private clipboard + browser open), `/ocr` (offline English/Indonesian via `ocrs`), `/copy`, or `/save`.
- **Live-reloading TOML config & themes:** Dark / Light / System mode, Windows system accent color, Mica / Acrylic / Solid backdrop, custom hotkey, and autostart toggle (`/autostart on`).
- **Strictly offline by default + manual `/update`:** Never phones home in the background. Run `/update` (or tray → *Check for Updates*) to check GitHub Releases, verify SHA-256, and update `four.exe` in-place.

---

## Requirements

- **OS:** Windows 11 (x64)
- **Optional — Instant File Search (`/f` / `/file`):** [voidtools Everything](https://www.voidtools.com/downloads/) (v1.4 or v1.5 Alpha) running in the background.
  - FOUR works completely fine without Everything; `/f` will prompt you with a 1-click `winget install voidtools.Everything` option if it isn't running.
- **Optional — Offline OCR (`/ocr`):** On the very first `/ocr` run, FOUR downloads the ~8 MB `ocrs` ONNX models once into `%LOCALAPPDATA%\FOUR\models\`, then runs 100% offline.

---

## Quick Reference

### Punctuation Prefixes
| Prefix | Mode | Example |
|---|---|---|
| *(none)* | Fuzzy app search + auto-detect (math, URL, Windows path, web fallback) | `vsc`, `chorme`, `10 / 2`, `github.com` |
| `>` | Run in **cmd** (`Enter` inline output · `Shift+Enter` Windows Terminal) | `> ipconfig` |
| `>>` | Run in **PowerShell** (`Enter` inline output · `Shift+Enter` Windows Terminal) | `>> Get-Date` |
| `!>` / `!>>` | Run **cmd / PowerShell as Administrator** (UAC) | `!> sfc /scannow` |
| `! ` | Search & launch **app as Administrator** (UAC) | `! notepad` |
| `=` | **Calculator & unit converter** (`Enter` copy · `Shift+Enter` copy equation) | `= 2^10`, `= 5 km to miles` |

### Slash Commands (`/`)
| Command | Aliases | Description |
|---|---|---|
| `/help [topic\|cmd]` | `/?` | Overview or detailed help (`/help prefixes`, `/help keys`, `/help save`) |
| `/file <query>` | `/f`, `/files` | Instant file search via Everything |
| `/kill <name>` | — | Search & terminate a running process |
| `/media [filter]` | `/m` | Interactive Now Playing card (also `/pp`, `/play`, `/pause`, `/next`, `/prev`) |
| `/google <query>` | `/g` | Web search (also `/yt` / `/youtube`, `/gh` / `/github`, `/w` / `/wiki`, `/tr` / `/translate`) |
| `/qr [--copy]` | — | Decode QR code from pasted image (URL / Wi-Fi copy & connect / text) |
| `/lens [engine]` | — | Reverse image search in browser without auto-uploading |
| `/ocr` | — | Offline English/Indonesian text extraction from pasted image |
| `/save [name] [--dir <path>]` | `/s` | Save pasted image as PNG to `%USERPROFILE%\Pictures\FOUR\` |
| `/copy` | — | Copy attached image back to clipboard |
| `/config [folder]` | `/cfg` | Open `%APPDATA%\FOUR\config.toml` (or its folder) |
| `/theme [dark\|light\|system]` | — | Switch color theme live |
| `/autostart [on\|off]` | — | Toggle starting FOUR on Windows login (blank = toggle) |
| `/vol [0-100\|+10\|-10]` | `/volume` | Check or adjust Windows speaker volume |
| `/mute [on\|off]` | — | Toggle or set speaker mute (blank = toggle) |
| `/mic [on\|off]` | `/microphone` | Toggle or mute/unmute your default microphone (blank = toggle) |
| `/bright [0-100\|+10\|-10]` | `/brightness` | Check or adjust laptop display brightness |
| `/wifi [on\|off]` / `/bt [on\|off]` | `/bluetooth` | Toggle or set Wi-Fi / Bluetooth radios (blank = toggle) |
| `/power [saver\|balanced\|high]` | — | Switch Windows power plan |
| `/lock` · `/sleep` · `/signout` · `/emptybin` | `/logout`, `/trash` | Lock PC, sleep, sign out, or empty Recycle Bin |
| `/restart [--now]` · `/shutdown [--now]` | `/reboot`, `/poweroff` | Restart or shut down Windows (confirms before acting) |
| `/settings [page]` | `/set` | Open Windows 11 Settings (`wifi`, `bt`, `sound`, `display`, `battery`, `apps`, `update`) |
| `/reload` | `/r` | Reload `config.toml` and refresh app index |
| `/update [--check]` | — | Manually check GitHub Releases & update `four.exe` in-place |
| `/quit` | `/exit`, `/q` | Exit FOUR cleanly |

---

## Configuration

FOUR creates a well-commented config file on first launch at `%APPDATA%\FOUR\config.toml` (type `/config` to open it). Saving changes reloads live; if there is a TOML syntax error, FOUR keeps your last valid config and displays the error in the footer.

To enable in-app `/update` for a fork, set `update_repo = "your-username/FOUR"` under `[general]` (defaults to `Ryuzora/FOUR`).

---

## Building from Source

Requires Rust `1.94+` (tested on `1.100.1`, `edition = "2024"`) and Visual Studio C++ Build Tools (Windows 11 SDK).

```powershell
# Run automated unit tests
cargo test

# Build optimized standalone single-file executable (~target\release\four.exe)
cargo build --release
```

---

## Roadmap / Future Work

Planned features for upcoming releases (all designed to keep **0 idle CPU**):

- **Window switcher** — Fuzzy-search open windows and jump straight to any window.
- **Clipboard history** — Searchable text & image history with privacy controls (excluded apps, max items, clear command).
- **Inline English ↔ Indonesian translation & dictionary** — On-demand `/tr id>en <text>` / `/tr --id-en <text>` plus an optional lightweight offline EN↔ID wordlist.
- **Emoji picker & screen color picker** — Instant emoji search/copy and a pixel eyedropper for hex colors.
- **UI & interaction polish** — Mouse click/hover on result rows, scrolling inside long inline command output, album art thumbnails on `/m`, and configurable vertical window offset.
- **Full Windows IME support** — Native IMM32 composition & candidate window support for CJK and dead-key input.
- **Plugin system** — Lazy-loaded, time-limited user plugins (Lua / Rhai / WASM) without impacting idle performance.
- **Snippets & quick notes** — Fast text expansion and scratchpad notes.

---

## License

Licensed under the [MIT License](LICENSE).

## Future Works


## NOTE
> v1 is MVP release. More features will be added soon and already planned.
> see [Future Works](#future-works) to see planned features
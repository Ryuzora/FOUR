<p align="center">
  <img src="assets/four.png" width="96" height="96" alt="FOUR logo" />
</p>

# This is FOUR

**Ultra-light, keyboard-first smart launcher for Windows 11 — written in Rust.**

Built with native Win32, Direct2D, DirectWrite, DirectComposition, and Windows 11 Mica/Acrylic backdrops. Designed to consume **0 CPU cycles when hidden** and pop up in milliseconds.

> [!NOTE]
> FOUR is actively evolving! More features are already planned for upcoming releases — see [Future Works](#future-works) for what's coming next.

---

## Installation

1. Download **`four-windows-x64.exe`** from the [**Latest GitHub Release**](https://github.com/Ryuzora/FOUR/releases/latest).
2. Place it in a permanent folder (for example `C:\Tools\FOUR\four.exe`) and run it — no installer required.
3. Press **`Alt+Space`** anywhere to summon FOUR!
   - Optional: run **`/autostart on`** inside FOUR to launch it automatically when you sign into Windows.
   - Future updates: run **`/update`** inside FOUR (or right-click the system tray icon → *Check for Updates*) to verify SHA-256 and update in-place without reinstalling.

---

## Features

- **Zero-idle-CPU architecture:** Event-driven `GetMessageW` loop, Windows EcoQoS (Efficiency Mode) enabled whenever hidden, zero background render loops, zero polling, and low-power integrated GPU selection (never wakes discrete laptop GPUs).
- **Modern translucent glass UI (v1.1):** Compact floating search bar on summon (`Down` expands your top frecency apps), 2-stop diagonal gradients over Mica/Acrylic, crisp `1px` specular glass border, ~80 ms fade-in, native Direct2D **Lucide vector icons**, fuzzy **matched-character highlighting**, and styled **keycap pills**.
- **4 built-in presets + custom `.toml` themes with live preview:** Built-in `emerald`, `dark`, `light`, and `system` presets, plus drop-in custom `.toml` theme files in `%APPDATA%\FOUR\themes\` (browse 14 ready-made themes in [`themes/`](themes) or create your own!). Typing `/theme` immediately shows every available theme with color-swatch tiles, live full-window preview as you hover/arrow through them, and `Tab` autofill.
- **Full mouse & smooth scrolling (v1.1):** Mouse wheel and `PageUp`/`PageDown` scroll cleanly through up to 64 results and long inline command outputs (`> ipconfig /all`, `/help`), hover highlights rows without fighting a stationary cursor, clicking inside the search bar places the caret, and `Click` / `Shift+Click` / `Ctrl+Shift+Click` trigger primary, secondary, and Administrator actions.
- **Smart fuzzy app search:** Indexes both Start Menu (`.lnk`) and Microsoft Store / UWP apps (`FOLDERID_AppsFolder`), supports initials (`vsc` → Visual Studio Code), typo tolerance (`chorme` → Chrome), custom aliases, frecency, and learned query picks.
- **First-class shell execution:** `>` (cmd) and `>>` (PowerShell) run hidden with scrollable inline output inside FOUR (`Enter`) or open in Windows Terminal (`Shift+Enter`), plus `!>` / `!>>` / `! ` for elevated Administrator UAC execution.
- **Unified `/` commands:** Consistent slash commands with parameters, `Tab` autocomplete, and built-in `/help [topic]`.
- **Offline calculator & unit converter:** Powered by `fend-core` (`= 2^10`, `= 5 km to miles`, or auto-detected without `=`).
- **Instant file search (`/f`):** Queries voidtools Everything over IPC (supports both v1.4 and v1.5 / `1.5a`).
- **Windows 11 Media Control (`/m`, `/pp`, `/next`, `/prev`):** Control Spotify, YouTube, VLC, and any Windows media session with zero background subscriptions.
- **System Controls (toggle-by-default):** Volume (`/vol`), speaker & mic mute (`/mute`, `/mic`), laptop brightness (`/bright`), Wi-Fi & Bluetooth toggles (`/wifi`, `/bt`), power plan (`/power`), `/lock`, `/sleep`, `/restart`, `/shutdown`, `/signout`, `/emptybin`, and quick Windows Settings (`/settings`).
- **3-tier custom plugin system & `/plugins` manager (v1.2):** Create zero-code custom commands in `plugin.toml` (like `/gitpush <msg>`), instant sandboxed **Rhai** scripts (`< 1 ms`, pure Rust), or full external scripts (`PowerShell` / `Python` / `Node` / `.exe`) over JSON — all lazy-loaded with **0% idle CPU**. Browse starter plugins (Emoji Picker, Screen Color Picker, YouTube Downloader, Git Quick Push, Dev Tools) and the AI-ready guide in [`plugins/`](plugins) ([`PLUGIN_GUIDE.md`](plugins/PLUGIN_GUIDE.md)).
- **Smart image paste (`Ctrl+V`):** Paste screenshots or image files to get a thumbnail chip and run `/qr` (URL open, Wi-Fi password copy & one-click WLAN connect), `/lens` (private clipboard + browser open), `/ocr` (offline English/Indonesian via `ocrs`), `/copy`, or `/save`.

---

## Requirements

- **OS:** Windows 11 (x64)
- **Optional — Instant File Search (`/f` / `/file`):** [voidtools Everything](https://www.voidtools.com/downloads/) (v1.4 or v1.5 Alpha) running in the background.
  - FOUR works completely fine without Everything; `/f` prompts you with a 1-click `winget install voidtools.Everything` option if it isn't running.
- **Optional — Offline OCR (`/ocr`):** On the very first `/ocr` run, FOUR downloads the ~8 MB `ocrs` ONNX models once into `%LOCALAPPDATA%\FOUR\models\`, then runs 100% offline.

---

## Quick Reference

### Keyboard & Mouse Controls
| Input | Action |
|---|---|
| `Alt+Space` | Summon or hide FOUR (customizable in `config.toml`) |
| `Enter` / `Left Click` | Run primary action (or copy output when an inline output panel is open) |
| `Shift+Enter` / `Shift+Click` | Run secondary action (reveal folder, open in Windows Terminal, copy URL/equation, next track) |
| `Ctrl+Enter` | Show detailed description, help, and available keys for the selected item |
| `Ctrl+Shift+Enter` / `Ctrl+Shift+Click` | Run elevated as Administrator (UAC) |
| `↑` `↓` / `Mouse Wheel` / `PgUp` `PgDn` | Navigate results (press `↓` on an empty bar to browse top apps) or scroll inline output |
| `Tab` | Autocomplete `/` commands, search engines, and `/theme` presets |
| `Ctrl+V` | Paste text, or attach a clipboard screenshot / image file for `/qr`, `/lens`, `/ocr`, `/save` |
| `Esc` | Close output panel → clear text → detach image → hide FOUR |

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
| `/config [folder\|themes]` | `/cfg` | Open `%APPDATA%\FOUR\config.toml` (or `folder` / `themes` directory) |
| `/theme [<name>\|folder]` | — | Instant theme list with color swatches, live full-window preview, & `Tab` autofill (`Enter` saves) |
| `/plugins [folder\|reload]` | `/plugin`, `/pl` | Manage custom plugins (toggle enable/disable, open folder, hot-reload) |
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

## Configuration & Themes

FOUR creates a well-commented config file on first launch at `%APPDATA%\FOUR\config.toml` (type **`/config`** inside FOUR to open it). Saving changes reloads live; if there is a TOML syntax error, FOUR keeps your last valid config and displays the error banner.

```toml
[layout]
top_offset_percent = 17         # Vertical distance from top of screen (5..50)
search_bar_height = 60          # Top search bar height (logical px)
row_height = 50                 # Result row height (logical px)
show_logo = true                # Show FOUR clover logo in search bar
show_results_when_empty = false # Compact bar on summon; expands as you type or press Down
show_footer = "always"          # "always" (key hints bar) | "auto" (only on toast/error) | "never"
badge_style = "icons"           # "icons" (Lucide vector icons) | "text" | "none"
animate_show = true             # Crisp ~80 ms fade-in on summon (0% idle CPU)

[theme]
mode = "emerald"                # Built-in ("emerald" | "dark" | "light" | "system") or any `<name>` from themes\<name>.toml
backdrop = "mica"               # "mica" | "acrylic" | "solid"
accent = "preset"               # "preset" | "system" | "#10B981"
opacity = 0.88                  # Surface alpha (0.40 .. 1.00)

[theme.colors]
# Optional per-slot hex overrides (#RRGGBB or #RRGGBBAA) applied on top of any theme:
# bg_gradient = ["#141D1B", "#11141C"]
# border = "#34D39933"
# accent = "#2AD094"
```

### Custom Theme Files (`themes/*.toml`)

FOUR comes with **4 built-in presets** (`emerald`, `dark`, `light`, `system`) and supports standalone `.toml` theme files so you can install community themes or create your own:

1. Browse 14 ready-made themes in the [**`themes/`**](themes) folder of this repository:
   - **Pastel & Light Gradients:** `babypink` (baby pink → white), `skywhite` (pastel sky → white), `matcha` (matcha sage → ivory), `latte` (Catppuccin Latte)
   - **Dark & Neon Gradients:** `catppuccin`, `tokyonight`, `nord`, `rosepine`, `dracula`, `gruvbox`, `everforest`, `cyberpunk`, `sunset`, `monokai`
2. Run **`/theme folder`** (or **`/config themes`**) inside FOUR to open `%APPDATA%\FOUR\themes\`.
3. Drop any `<name>.toml` file into that folder — type **`/theme`** inside FOUR to see its color swatch, arrow/hover over it for an instant **live full-window preview**, press `Tab` to autofill, and press `Enter` to save (or `Esc` to revert)!

Creating your own theme (`%APPDATA%\FOUR\themes\mytheme.toml`) is just a few lines:

```toml
name = "My Custom Theme"
is_dark = true
bg_gradient = ["#1A1B26", "#16161E"] # or `bg = "#1A1B26"` for a solid surface
border = "#7AA2F733"
text = "#C0CAF5"
subtext = "#8B95BF"
placeholder = "#646E96"
accent = "#7AA2F7"
selection_bg = "#7AA2F729"
```

To enable in-app `/update` for a fork, set `update_repo = "your-username/FOUR"` under `[general]` (defaults to `Ryuzora/FOUR`).

---

## Plugins

Extend FOUR with your own `/commands` — all lazy-loaded (**0% idle CPU**):

1. Browse ready-made starter plugins in [**`plugins/`**](plugins) (`emoji`, `colorpicker`, `yt-download`, `gitpush`, `devtools`).
2. Run **`/plugins folder`** inside FOUR and drop any plugin folder into `%APPDATA%\FOUR\plugins\`.
3. Run **`/plugins`** anytime to enable/disable plugins live (`Enter` toggles, `Shift+Enter` opens folder, `Ctrl+Enter` shows help).

> [!TIP]
> **Want to build your own plugin without coding?**
> Use our ready-to-paste [**AI Agent Prompt**](plugins/PLUGIN_GUIDE.md#copy-paste-ai-agent-prompt) in [**`PLUGIN_GUIDE.md`**](plugins/PLUGIN_GUIDE.md) — paste it into ChatGPT, Claude, or Gemini, describe what you want (e.g., a YouTube downloader, Git push shortcut, or custom tool), and drop the generated files into `/plugins folder`!

See [**`plugins/PLUGIN_GUIDE.md`**](plugins/PLUGIN_GUIDE.md) for the complete guide covering zero-code `plugin.toml` commands, sandboxed Rhai scripts, and external PowerShell/Python/Node plugins.

- **Browse community creations:** [**`#four-plugin`**](https://github.com/topics/four-plugin) · [**`#four-theme`**](https://github.com/topics/four-theme) · [**Community Plugins List**](plugins/PLUGIN_GUIDE.md#community-plugins)

---

## Building from Source

Requires Rust `1.94+` (tested on `1.100.1`, `edition = "2024"`) and Visual Studio C++ Build Tools (Windows 11 SDK).

```powershell
# Run automated unit tests
cargo test

# Build optimized standalone single-file executable (target\release\four.exe)
cargo build --release
```

---

## Future Works

Planned features for upcoming releases (all designed to keep **0 idle CPU**):

- **Window switcher** — Fuzzy-search open windows and jump straight to any window.
- **Clipboard history** — Searchable text & image history with privacy controls (excluded apps, max items, clear command).
- **Inline English ↔ Indonesian translation & dictionary** — On-demand `/tr id>en <text>` / `/tr --id-en <text>` plus an optional lightweight offline EN↔ID wordlist.
- **Full Windows IME support** — Native IMM32 composition & candidate window support for CJK and dead-key input.
- **Snippets & quick notes** — Fast text expansion and scratchpad notes.

---

## License

Licensed under the [MIT License](LICENSE).

# FOUR Plugin Developer Guide (+ AI Agent Prompt)

FOUR plugins are **100% lazy-loaded** — they only execute when you type their `/command`, keeping idle CPU at **0%**.

> [!TIP]
> **Just want an AI to build a plugin for you?** Jump straight to the [**Copy-Paste AI Agent Prompt**](#copy-paste-ai-agent-prompt) at the bottom — paste it into ChatGPT, Claude, or Gemini, describe what you want, and drop the generated folder into `%APPDATA%\FOUR\plugins\`.

---

## Quick Install
1. Run **`/plugins folder`** inside FOUR to open `%APPDATA%\FOUR\plugins\`.
2. Copy any plugin folder (for example `emoji/`, `colorpicker/`, `gitpush/`, `devtools/`) into `%APPDATA%\FOUR\plugins\`.
3. FOUR detects it live! Type **`/plugins`** to see all installed plugins, press `Enter` to enable/disable, or `Shift+Enter` to open a plugin's folder.

---

## Folder Structure

Every plugin is a folder inside `%APPDATA%\FOUR\plugins\<plugin-id>\` containing a `plugin.toml` manifest (plus an optional script file):

```text
%APPDATA%\FOUR\plugins\
└── my-plugin\
    ├── plugin.toml      # Required: plugin metadata & /commands
    └── main.rhai        # Optional: Tier B Rhai script (or pick.ps1 / main.py for Tier C)
```

---

## The 3 Plugin Tiers

### Tier A — Declarative Custom Commands (`plugin.toml` only, Zero Code)
Great for personal commands like `/gitpush <msg>`, opening project workspaces, or launching scripts.

```toml
[plugin]
name = "Git Quick Tools"
version = "1.0.0"
description = "Commit and push with one command"

[[commands]]
command = "gitpush"
aliases = ["gp"]
usage = "/gitpush <commit message>"
description = "Stage, commit, and push to origin"
primary_hint = "Commit & Push"    # Shown in footer for Enter
secondary_hint = "Plugin Folder"  # Shown in footer for Shift+Enter
help = "Stages all files, commits with your message, and pushes to origin." # Shown on Ctrl+Enter
icon = "ZAP"
action = "shell"        # shell | open_url | launch | copy | paste | panel | toast | exec
shell = "powershell"    # powershell | cmd
cwd = "C:\\path\\to\\your\\repo"
run = "git add . ; git commit -m \"{query}\" ; git push"
inline = false          # true = scrollable Output Panel inside FOUR, false = Windows Terminal
elevated = false        # true = Administrator UAC
# Optional custom Shift+Enter action (defaults to opening the plugin folder if omitted):
# secondary_action = "launch"   # shell | open_url | launch | copy | paste | panel | toast
# secondary_run = "%USERPROFILE%\\Downloads"
```

**Template placeholders** supported in `run`, `secondary_run`, `cwd`, `panel_title`, and `exec_args`:
- `{query}` — full text typed after `/command`
- `{query_url}` — URL percent-encoded query
- `{arg1}`, `{arg2}` — first / second whitespace-separated argument
- `{plugin_dir}` — absolute path to this plugin's folder
- `%ENV_VAR%` — any Windows environment variable (e.g. `%USERPROFILE%`, `%APPDATA%`)

---

### Tier B — Embedded Sandboxed Rhai Scripts (`entry = "main.rhai"`)
Runs **inside `four.exe`** in **< 1 ms** with **zero external installs** and an operation-count sandbox cap (`50,000` ops) so an infinite loop can never freeze FOUR.

`plugin.toml`:
```toml
[plugin]
name = "My Rhai Plugin"
version = "1.0.0"
description = "Instant offline helper"
entry = "main.rhai"

[[commands]]
command = "shout"
aliases = ["sh"]
usage = "/shout <text>"
description = "Convert text to UPPERCASE"
icon = "ZAP"
```

`main.rhai`:
```rhai
// Must define `fn on_query(ctx)` returning an array of result maps.
// `ctx` fields: ctx.cmd (String), ctx.query (String), ctx.args (Array), ctx.plugin_dir (String)
fn on_query(ctx) {
    let q = ctx.query;
    q.trim();
    let up = q.to_upper();
    if up == "" {
        return [#{ title: "Type text after /shout...", subtitle: "Example: /shout hello", icon: "ZAP" }];
    }
    [
        #{
            title: up,
            subtitle: "Enter = copy · Shift+Enter = auto-paste",
            icon: "COPY",
            primary_hint: "Copy Uppercase",
            secondary_hint: "Auto-Paste",
            help: "Converts your query to uppercase and copies or pastes it.",
            primary: #{ type: "copy", value: up },
            secondary: #{ type: "paste", value: up }
        }
    ]
}
```

**Built-in Rhai helper functions provided by FOUR:**
- `b64_encode(str)` / `b64_decode(str)`
- `url_encode(str)`
- `uuid_v4()`
- `now_unix()` (seconds since Unix epoch)
- `read_plugin_file(ctx.plugin_dir, "data.txt")` (sandboxed read of a UTF-8 file inside your plugin folder, max 512 KB)

---

### Tier C — External Process Plugins (`exec` or `action = "exec"`)
Use **PowerShell, Python, Node, Go, or a compiled `.exe`** for full OS/API freedom (e.g. screen color picker, web APIs, databases). Runs on a background worker thread with timeout + cancel-on-type.

- **Query-time external plugin (`exec = "python main.py"` under `[plugin]`):**
  - FOUR passes JSON on stdin `{"cmd":"...","query":"...","plugin_dir":"..."}` and env vars `FOUR_PLUGIN_CMD`, `FOUR_PLUGIN_QUERY`, `FOUR_PLUGIN_DIR`.
  - Script prints a JSON array of result objects to stdout:
    ```json
    [
      {
        "title": "Result Title",
        "subtitle": "Description",
        "icon": "WEB",
        "primary": { "type": "open_url", "value": "https://example.com" },
        "secondary": { "type": "copy", "value": "https://example.com" }
      }
    ]
    ```
- **Action-time external plugin (`action = "exec"` on a `[[commands]]` entry, like `colorpicker/`):**
  - Only runs when the user presses `Enter` (not while typing!).
  - Script prints a single JSON action response to stdout:
    ```json
    { "type": "copy", "value": "#FF6188", "toast": "Picked #FF6188 — copied!", "hide": false }
    ```
    Supported `type` values: `"copy"`, `"paste"`, `"panel"` (`title` + `body`), `"open_url"`, `"toast"`.

---

## Reference: Actions & Icons

### Supported Action Objects (`primary` & `secondary`)
| `type` | Fields | Behavior |
|---|---|---|
| `copy` | `value` | Copy text to clipboard & hide FOUR |
| `paste` | `value` | Copy text, hide FOUR, and auto-paste (`Ctrl+V`) into previous app |
| `panel` | `title`, `body` | Open FOUR's scrollable multi-line Output Panel (`↵ Copy` / `Esc`) |
| `open_url` | `value` | Open URL in default browser |
| `launch` | `value`, `elevated?` | Open local file, folder, or app |
| `shell` | `value`, `shell?` (`"powershell"`/`"cmd"`), `cwd?`, `inline?`, `elevated?` | Run shell command inline or in Windows Terminal |
| `fill` | `value` | Replace FOUR's search bar text |
| `toast` | `value` | Show footer toast message without hiding FOUR |
| `exec` | `program`, `args`, `cwd?`, `timeout_ms?` | Run external command on Enter and handle its JSON response |

### Supported Lucide Vector Icon Tags (`icon`)
`CMD`, `ADMIN`, `CALC`, `WEB`, `URL`, `DIR`, `FILE`, `MEDIA`, `PLAY`, `PAUSE`, `KILL`, `HELP`, `SETTINGS`, `PALETTE`, `REFRESH`, `ZAP`, `QR`, `CAMERA`, `SCAN`, `DOWNLOAD`, `COPY`, `VOL`, `MUTE`, `MIC`, `SUN`, `MOON`, `WIFI`, `BT`, `LOCK`, `POWER`, `LOGOUT`, `TRASH`, `INFO`, `SPARK`

---

## Copy-Paste AI Agent Prompt

Want an AI coding agent (ChatGPT, Claude, Gemini, Antigravity, Cursor, etc.) to build a custom FOUR plugin for you? Copy and paste the block below, replace `<DESCRIBE YOUR PLUGIN HERE>` at the bottom, and drop the generated files into `%APPDATA%\FOUR\plugins\<plugin-id>\`:

````markdown
You are creating a plugin for **FOUR** (an ultra-light Windows 11 launcher written in Rust).
Output ONLY the exact files to place inside `%APPDATA%\FOUR\plugins\<plugin-id>\`.

### FOUR Plugin Architecture Rules
1. Every plugin folder MUST contain `plugin.toml` with `[plugin]` metadata (`name`, `version`, `description`, and optional `entry` or `exec`) and one or more `[[commands]]` entries (`command`, `aliases`, `usage`, `description`, `icon`, plus recommended `primary_hint`, `secondary_hint`, and `help` — FOUR shows `primary_hint` / `secondary_hint` in the always-visible footer and opens `help` in an Output Panel when the user presses `Ctrl+Enter`).
2. Choose the simplest tier that fits the task:
   - **Tier A (Declarative, zero code):** Set `action` directly on `[[commands]]` (`"shell" | "open_url" | "launch" | "copy" | "paste" | "panel" | "toast" | "exec"`), `run` (supports `{query}`, `{query_url}`, `{arg1}`, `{arg2}`, `{plugin_dir}`, `%ENV_VAR%`), optional `shell` (`"powershell"` or `"cmd"`), `cwd`, `inline` (`true` = FOUR Output Panel, `false` = Windows Terminal), `elevated`. To customize `Shift+Enter` in Tier A (defaults to opening the plugin folder), set `secondary_action`, `secondary_run`, and optional `secondary_shell`, `secondary_cwd`, `secondary_inline`, `secondary_elevated`.
   - **Tier B (Sandboxed Rhai script):** Set `entry = "main.rhai"` in `[plugin]`. Write `fn on_query(ctx)` in `main.rhai` where `ctx` has `ctx.cmd`, `ctx.query`, `ctx.args`, `ctx.plugin_dir`. Return an array of maps `#{ title, subtitle, icon, primary_hint?, secondary_hint?, help?, primary: #{ type, value, ... }, secondary: #{ ... } }`. Note: in Rhai, `s.trim()` mutates `s` in-place and returns `()` (write `let q = ctx.query; q.trim();`). Built-in Rhai helpers: `b64_encode(s)`, `b64_decode(s)`, `url_encode(s)`, `uuid_v4()`, `now_unix()`, `read_plugin_file(ctx.plugin_dir, "file.txt")` (reads a UTF-8 file strictly inside the plugin folder). Keep loops small (250,000 op sandbox cap).
   - **Tier C (External script — PowerShell/Python/Node):** Either set `exec = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File main.ps1"` in `[plugin]` (reads JSON `{cmd, query, plugin_dir}` from stdin, prints JSON array of `{title, subtitle, icon, primary_hint?, secondary_hint?, help?, primary, secondary}` to stdout), OR set `action = "exec"`, `exec_program`, `exec_args` on `[[commands]]` to run only on Enter (prints JSON `{type: "copy"|"paste"|"panel"|"open_url"|"toast", value, title?, body?, toast?, hide?}`).
3. Valid action `type` values: `"copy"`, `"paste"` (auto-pastes Ctrl+V into previous app), `"panel"` (`title` + `body`), `"open_url"`, `"launch"`, `"shell"`, `"fill"`, `"toast"`, `"exec"`.
4. Valid `icon` tags: `CMD`, `ADMIN`, `CALC`, `WEB`, `URL`, `DIR`, `FILE`, `MEDIA`, `PLAY`, `PAUSE`, `KILL`, `HELP`, `SETTINGS`, `PALETTE`, `REFRESH`, `ZAP`, `QR`, `CAMERA`, `SCAN`, `DOWNLOAD`, `COPY`, `VOL`, `MUTE`, `MIC`, `SUN`, `MOON`, `WIFI`, `BT`, `LOCK`, `POWER`, `LOGOUT`, `TRASH`, `INFO`, `SPARK`.
5. Also include a short `README.md` inside the plugin folder documenting its `/command(s)`, `Enter` / `Shift+Enter` / `Ctrl+Enter` controls, any requirements, and 1-line install instructions (`%APPDATA%\FOUR\plugins\`).
6. Keep plugins 100% on-demand (no background daemons or infinite loops) and Windows 11 compatible.

### My Plugin Request
Build a FOUR plugin that does: <DESCRIBE YOUR PLUGIN HERE>
````

---

## Community Plugins

Browse all community-made plugins automatically via the [**`four-plugin`**](https://github.com/topics/four-plugin) GitHub topic (and [**`four-theme`**](https://github.com/topics/four-theme) for themes)!

| Plugin | Description | Tier | Author | Link |
|---|---|---|---|---|
| *Be the first!* | *Share your FOUR plugin via Pull Request* | — | — | — |

### How to Share Your Plugin
1. Publish your plugin folder (`plugin.toml`, script, and `README.md`) in your own GitHub repository.
2. Add the **`four-plugin`** topic to your GitHub repo so people can discover it automatically under [`github.com/topics/four-plugin`](https://github.com/topics/four-plugin).
3. *(Optional)* Open a 1-line Pull Request adding your plugin to the **Community Plugins** table above!


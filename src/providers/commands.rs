//! Built-in `/commands` registry, dynamic search-engine commands, Tab autocomplete,
//! and self-documenting `/help [topic]`.

#![forbid(unsafe_code)]

use crate::config::schema::BUILTIN_THEMES;
use crate::core::command_args::{CommandArgs, CommandSpec};
use crate::core::ranker::substring_utf16_indices;
use crate::core::router::SearchEngine;
use crate::core::{Action, IconRef, ResultItem};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "help",
        aliases: &["?"],
        usage: "/help [command|topic]",
        description: "Show everything FOUR can do, or detailed help for a command/topic",
        help_detail: "Usage: /help [command|topic]\n\
                      Topics: prefixes, keys, shell, image, media, search\n\
                      Examples:\n\
                      • /help          — full quick-reference overview\n\
                      • /help prefixes — list all punctuation prefixes and /commands\n\
                      • /help keys     — list all keyboard shortcuts\n\
                      • /help save     — detailed flags & examples for /save",
        requires_image: false,
        completions: &[
            "prefixes", "keys", "shell", "image", "media", "search", "system", "file", "kill",
            "vol", "mute", "mic", "bright", "wifi", "bt", "power", "settings", "save", "qr",
            "lens", "ocr", "theme", "config", "reload", "update", "quit",
        ],
    },
    CommandSpec {
        name: "file",
        aliases: &["f", "files"],
        usage: "/file <query>  (or /f <query>)",
        description: "Instant file search via voidtools Everything",
        help_detail: "Usage: /f <filename> or /file <filename>\n\
                      Example: /f laporan.docx\n\
                      Enter = open file · Shift+Enter = reveal in Windows Explorer\n\
                      Requires voidtools Everything (v1.4 or v1.5a) running in the background.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "kill",
        aliases: &[],
        usage: "/kill <process>",
        description: "Search and terminate a running Windows process",
        help_detail: "Usage: /kill <process name>\n\
                      Example: /kill notepad — lists matching processes; Enter terminates.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "media",
        aliases: &["m"],
        usage: "/media [filter]  (or /m)",
        description: "Open Now Playing card to control Spotify, YouTube, and Windows media",
        help_detail: "Usage: /m or /media\n\
                      Also: /pp (toggle play/pause), /play, /pause, /next, /prev.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "config",
        aliases: &["cfg"],
        usage: "/config [folder|themes]",
        description: "Open config.toml in your editor (or open config / themes folder)",
        help_detail: "Usage: /config [folder|themes]\n\
                      • /config        — opens %APPDATA%\\FOUR\\config.toml in your default editor\n\
                      • /config folder — opens %APPDATA%\\FOUR\\ in Windows Explorer\n\
                      • /config themes — opens %APPDATA%\\FOUR\\themes\\ to add custom .toml themes",
        requires_image: false,
        completions: &["folder", "themes"],
    },
    CommandSpec {
        name: "reload",
        aliases: &["r"],
        usage: "/reload",
        description: "Reload config.toml and refresh the installed app index",
        help_detail: "Usage: /reload\n\
                      Re-scans Start Menu + Microsoft Store apps and reloads %APPDATA%\\FOUR\\config.toml.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "theme",
        aliases: &[],
        usage: "/theme [<name>|folder]",
        description: "Switch built-in or custom .toml theme live and save to config.toml",
        help_detail: "Usage: /theme [<name>|folder]\n\
                      • Built-in presets: emerald, dark, light, system\n\
                      • Custom themes: drop `<name>.toml` into %APPDATA%\\FOUR\\themes\\ (run `/theme folder` or `/config themes`)\n\
                      • Your active theme is saved automatically to %APPDATA%\\FOUR\\config.toml!",
        requires_image: false,
        completions: BUILTIN_THEMES,
    },
    CommandSpec {
        name: "plugins",
        aliases: &["plugin", "pl"],
        usage: "/plugins [folder|reload]",
        description: "Manage custom FOUR plugins (toggle enable/disable, open folder, reload)",
        help_detail: "Usage: /plugins [folder|reload]\n\
                      • /plugins        — list all plugins in %APPDATA%\\FOUR\\plugins\\ (Enter = toggle, Shift+Enter = open folder)\n\
                      • /plugins folder — open %APPDATA%\\FOUR\\plugins\\ in Explorer\n\
                      • /plugins reload — re-scan all plugins immediately",
        requires_image: false,
        completions: &["folder", "reload"],
    },
    CommandSpec {
        name: "autostart",
        aliases: &[],
        usage: "/autostart [on|off]  (blank = toggle)",
        description: "Toggle starting FOUR when Windows logs in",
        help_detail: "Usage: /autostart [on|off]\n\
                      • /autostart     — toggles Windows login autostart ON/OFF\n\
                      • /autostart on  — enables autostart (HKCU\\...\\Run)\n\
                      • /autostart off — disables autostart",
        requires_image: false,
        completions: &["on", "off"],
    },
    CommandSpec {
        name: "vol",
        aliases: &["volume"],
        usage: "/vol [0-100 | +10 | -10]",
        description: "Check or adjust Windows speaker volume",
        help_detail: "Usage: /vol [0-100 | +10 | -10]\n\
                      Examples: /vol (show current), /vol 50, /vol +10, /vol -15",
        requires_image: false,
        completions: &["0", "25", "50", "75", "100", "+10", "-10"],
    },
    CommandSpec {
        name: "mute",
        aliases: &[],
        usage: "/mute [on|off]  (blank = toggle)",
        description: "Toggle or set speaker mute",
        help_detail: "Usage: /mute [on|off]\n\
                      • /mute     — toggles speakers muted/unmuted\n\
                      • /mute on  — mute speakers\n\
                      • /mute off — unmute speakers",
        requires_image: false,
        completions: &["on", "off"],
    },
    CommandSpec {
        name: "mic",
        aliases: &["microphone"],
        usage: "/mic [on|off]  (blank = toggle)",
        description: "Toggle or mute/unmute your default microphone",
        help_detail: "Usage: /mic [on|off]\n\
                      • /mic     — toggles microphone mute ON/OFF\n\
                      • /mic off — mute microphone\n\
                      • /mic on  — unmute microphone",
        requires_image: false,
        completions: &["on", "off"],
    },
    CommandSpec {
        name: "bright",
        aliases: &["brightness"],
        usage: "/bright [0-100 | +10 | -10]",
        description: "Check or adjust laptop display brightness",
        help_detail: "Usage: /bright [0-100 | +10 | -10]\n\
                      Examples: /bright (show current), /bright 70, /bright +10, /bright -10",
        requires_image: false,
        completions: &["20", "50", "75", "100", "+10", "-10"],
    },
    CommandSpec {
        name: "wifi",
        aliases: &[],
        usage: "/wifi [on|off]  (blank = toggle)",
        description: "Toggle or set Windows Wi-Fi radio",
        help_detail: "Usage: /wifi [on|off] — leave blank to toggle Wi-Fi ON/OFF.",
        requires_image: false,
        completions: &["on", "off"],
    },
    CommandSpec {
        name: "bt",
        aliases: &["bluetooth"],
        usage: "/bt [on|off]  (blank = toggle)",
        description: "Toggle or set Windows Bluetooth radio",
        help_detail: "Usage: /bt [on|off] (or /bluetooth) — leave blank to toggle Bluetooth ON/OFF.",
        requires_image: false,
        completions: &["on", "off"],
    },
    CommandSpec {
        name: "power",
        aliases: &[],
        usage: "/power [saver|balanced|high]",
        description: "Switch Windows power plan",
        help_detail: "Usage: /power [saver|balanced|high]",
        requires_image: false,
        completions: &["balanced", "saver", "high"],
    },
    CommandSpec {
        name: "lock",
        aliases: &[],
        usage: "/lock",
        description: "Lock your Windows session immediately",
        help_detail: "Usage: /lock — locks Windows (same as Win+L).",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "sleep",
        aliases: &[],
        usage: "/sleep",
        description: "Put your PC to sleep",
        help_detail: "Usage: /sleep — suspends Windows to sleep mode.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "restart",
        aliases: &["reboot"],
        usage: "/restart [--now]",
        description: "Restart Windows (asks confirmation unless --now is passed)",
        help_detail: "Usage: /restart [--now] — run `/restart --now` to confirm immediate restart.",
        requires_image: false,
        completions: &["--now"],
    },
    CommandSpec {
        name: "shutdown",
        aliases: &["poweroff"],
        usage: "/shutdown [--now]",
        description: "Shut down Windows (asks confirmation unless --now is passed)",
        help_detail: "Usage: /shutdown [--now] — run `/shutdown --now` to confirm immediate shutdown.",
        requires_image: false,
        completions: &["--now"],
    },
    CommandSpec {
        name: "signout",
        aliases: &["logout"],
        usage: "/signout",
        description: "Sign out of your Windows user account",
        help_detail: "Usage: /signout (alias: /logout)",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "emptybin",
        aliases: &["trash"],
        usage: "/emptybin",
        description: "Empty the Windows Recycle Bin",
        help_detail: "Usage: /emptybin (alias: /trash)",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "settings",
        aliases: &["set"],
        usage: "/settings [wifi|bt|sound|display|battery|apps|update]",
        description: "Open a Windows 11 Settings page directly",
        help_detail: "Usage: /settings [wifi|bt|sound|display|battery|apps|update|startup]",
        requires_image: false,
        completions: &["wifi", "bt", "sound", "display", "battery", "apps", "update", "startup"],
    },
    CommandSpec {
        name: "pp",
        aliases: &["play", "pause"],
        usage: "/pp (also /play, /pause)",
        description: "Toggle play/pause on active Windows media (Spotify, YouTube, etc.)",
        help_detail: "Usage: /pp, /play, /pause, /next, /prev, or /m for the Now Playing card.",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "next",
        aliases: &["skip"],
        usage: "/next",
        description: "Skip to the next track in active Windows media",
        help_detail: "Usage: /next (alias: /skip)",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "prev",
        aliases: &["previous"],
        usage: "/prev",
        description: "Go back to the previous track in active Windows media",
        help_detail: "Usage: /prev (alias: /previous)",
        requires_image: false,
        completions: &[],
    },
    CommandSpec {
        name: "qr",
        aliases: &[],
        usage: "/qr [--copy]",
        description: "Decode QR code from pasted image",
        help_detail: "Usage: Paste an image with Ctrl+V, then run /qr [--copy]\n\
                      Supports URLs (open/copy), WIFI: (copy password / Shift+Enter connect), and plain text.",
        requires_image: true,
        completions: &["--copy"],
    },
    CommandSpec {
        name: "lens",
        aliases: &[],
        usage: "/lens [yandex|tineye]",
        description: "Reverse image search in browser without auto-uploading",
        help_detail: "Usage: Paste an image with Ctrl+V, then run /lens\n\
                      Keeps image on clipboard and opens Google Lens (or configured engine) in your browser.",
        requires_image: true,
        completions: &["yandex", "tineye"],
    },
    CommandSpec {
        name: "ocr",
        aliases: &[],
        usage: "/ocr [--copy]",
        description: "Extract English/Indonesian text from pasted image locally",
        help_detail: "Usage: Paste an image with Ctrl+V, then run /ocr [--copy]\n\
                      Runs 100% offline via ocrs (English + Indonesian Latin script).",
        requires_image: true,
        completions: &["--copy"],
    },
    CommandSpec {
        name: "save",
        aliases: &["s"],
        usage: "/save [name] [--dir <path>]",
        description: "Save pasted image as PNG to Pictures\\FOUR",
        help_detail: "Usage: /save [filename] [--dir <folder>]\n\
                      Examples:\n\
                      • /save                     — saves timestamped PNG to Pictures\\FOUR\n\
                      • /save receipt             — saves receipt.png\n\
                      • /save --dir Desktop shot  — saves shot.png to Desktop",
        requires_image: true,
        completions: &["--dir"],
    },
    CommandSpec {
        name: "copy",
        aliases: &[],
        usage: "/copy",
        description: "Copy held image back to clipboard",
        help_detail: "Usage: /copy — copies the currently held clipboard image back to the system clipboard.",
        requires_image: true,
        completions: &[],
    },
    CommandSpec {
        name: "update",
        aliases: &[],
        usage: "/update [--check]",
        description: "Manually check GitHub Releases and update FOUR in-place",
        help_detail: "Usage: /update [--check]\n\
                      Never runs in background. Verifies SHA-256 before swapping four.exe.",
        requires_image: false,
        completions: &["--check"],
    },
    CommandSpec {
        name: "debug",
        aliases: &[],
        usage: "/debug [logs]",
        description: "Open FOUR log folder or show diagnostic info",
        help_detail: "Usage: /debug [logs]\n\
                      • /debug logs — opens %LOCALAPPDATA%\\FOUR\\logs in Explorer\n\
                      • /debug      — shows version & log path",
        requires_image: false,
        completions: &["logs"],
    },
    CommandSpec {
        name: "quit",
        aliases: &["exit", "q"],
        usage: "/quit",
        description: "Exit FOUR cleanly and remove the system tray icon",
        help_detail: "Usage: /quit (aliases: /exit, /q)",
        requires_image: false,
        completions: &[],
    },
];

/// Returns matching `/command` and `/search_engine` items for the launcher result list.
pub fn query_commands(raw: &str, engines: &[SearchEngine]) -> Vec<ResultItem> {
    let args = CommandArgs::parse(raw);
    let q = args.name.as_str();

    let mut out = Vec::new();
    for spec in COMMANDS {
        let exact = spec.name == q || spec.aliases.contains(&q);
        let alias_starts = spec.aliases.iter().any(|a| a.starts_with(q));
        let matches = q.is_empty()
            || exact
            || spec.name.starts_with(q)
            || alias_starts
            || spec.description.to_ascii_lowercase().contains(q);

        if !matches {
            continue;
        }

        let subtitle = if exact {
            format!("{}  ·  {}", spec.usage, spec.description)
        } else {
            format!("{}  —  {}", spec.usage, spec.description)
        };

        let title = format!("/{}", spec.name);
        let match_indices = substring_utf16_indices(&title, q);
        out.push(ResultItem {
            id: format!("cmd:{}", spec.name),
            provider_id: "commands",
            title,
            subtitle,
            icon: IconRef::Builtin(command_icon_tag(spec.name)),
            score: if exact { 5000 } else { 3000 },
            match_indices,
            primary: Action::Custom {
                provider: "commands",
                payload: if exact {
                    raw.to_string()
                } else {
                    format!("/{}", spec.name)
                },
            },
            secondary: Some(Action::Custom {
                provider: "commands",
                payload: format!("/help {}", spec.name),
            }),
            elevated: None,
            primary_hint: Some("Run".to_string()),
            secondary_hint: Some("Help".to_string()),
            help_text: Some(spec.help_detail.to_string()),
        });
    }

    // Also include configured web search engines (`/google`, `/g`, `/youtube`, `/yt`, etc.).
    for eng in engines {
        let exact = eng.matches_name(q);
        let starts = eng.command.starts_with(q)
            || eng.aliases.iter().any(|a| a.starts_with(q))
            || eng.name.to_ascii_lowercase().contains(q);

        if !q.is_empty() && !exact && !starts {
            continue;
        }

        let alias_hint = if eng.aliases.is_empty() {
            format!("/{} <query>", eng.command)
        } else {
            let al: Vec<String> = eng.aliases.iter().map(|a| format!("/{a}")).collect();
            format!("/{} ({}) <query>", eng.command, al.join(", "))
        };

        let title = format!("/{}", eng.command);
        let match_indices = substring_utf16_indices(&title, q);
        out.push(ResultItem {
            id: format!("cmd:search:{}", eng.command),
            provider_id: "commands",
            title,
            subtitle: format!("{alias_hint}  —  Search {}", eng.name),
            icon: IconRef::Builtin("WEB"),
            score: if exact { 4900 } else { 2800 },
            match_indices,
            primary: Action::Custom {
                provider: "fill_input",
                payload: format!("/{} ", eng.command),
            },
            secondary: None,
            elevated: None,
            primary_hint: Some(format!("Search {}", eng.name)),
            secondary_hint: None,
            help_text: Some(format!(
                "Web Search Engine: {}\nUsage: {alias_hint}\nURL Template: {}\n\nTip: Customize or add engines under `[search_engines]` in `/config`.",
                eng.name, eng.url_template
            )),
        });
    }

    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    out
}

/// Computes `Tab` autocomplete for `/commands`, `/search_engines`, and parameter completions
/// (including user custom `.toml` theme names for `/theme`).
pub fn autocomplete(
    raw: &str,
    engines: &[SearchEngine],
    custom_theme_names: &[String],
) -> Option<String> {
    let body = raw.trim_start().strip_prefix('/')?;
    if !body.contains(' ') {
        let q = body.to_ascii_lowercase();
        if let Some(found) = COMMANDS
            .iter()
            .find(|c| c.name.starts_with(&q) || c.aliases.iter().any(|a| a == &q))
        {
            return Some(format!("/{} ", found.name));
        }
        if let Some(eng) = engines
            .iter()
            .find(|e| e.command.starts_with(&q) || e.aliases.iter().any(|a| a == &q))
        {
            return Some(format!("/{} ", eng.command));
        }
        return None;
    }

    let mut parts = body.splitn(2, ' ');
    let cmd_name = parts.next()?.to_ascii_lowercase();
    let arg_prefix = parts.next()?.trim_start().to_ascii_lowercase();
    let spec = find_spec(&cmd_name)?;

    if spec.name == "theme" {
        if let Some(builtin) = BUILTIN_THEMES.iter().find(|c| c.starts_with(&arg_prefix)) {
            return Some(format!("/theme {builtin}"));
        }
        if let Some(custom) = custom_theme_names
            .iter()
            .find(|c| c.starts_with(&arg_prefix))
        {
            return Some(format!("/theme {custom}"));
        }
        if "folder".starts_with(&arg_prefix) {
            return Some("/theme folder".to_string());
        }
        return None;
    }

    let completion = spec
        .completions
        .iter()
        .find(|c| c.starts_with(&arg_prefix))?;
    Some(format!("/{} {}", spec.name, completion))
}

/// Generates `/help` or `/help <command|topic>` text.
pub fn build_help_text(args: &CommandArgs) -> (String, String) {
    let topic = args
        .positional
        .first()
        .map(|s| s.trim_start_matches('/').to_ascii_lowercase());

    let Some(topic) = topic else {
        return (
            "FOUR Help — Overview (try /help prefixes, /help keys, or /help <command>)".to_string(),
            "PUNCTUATION PREFIXES:\n\
             • > cmd          Run in cmd (Enter = inline output, Shift+Enter = Windows Terminal)\n\
             • >> pwsh        Run in PowerShell (Enter = inline output, Shift+Enter = Terminal)\n\
             • !> / !>> / !   Run cmd, PowerShell, or app as Administrator (UAC)\n\
             • = expr         Calculator & unit converter (e.g. = 2^10, = 5 km to miles)\n\n\
             SLASH COMMANDS (all word-based tools & web searches):\n\
             • /f <query>     File search via Everything (or /file)\n\
             • /kill <name>   Terminate a running process\n\
             • /m             Media control Now Playing (also /pp, /next, /prev)\n\
             • /g /yt /gh /w /tr  Web search (/google, /youtube, /github, /wiki, /translate)\n\
             • /vol /mute /mic /bright /wifi /bt /lock /sleep /restart /shutdown /settings\n\
             • /config /theme /reload /autostart /update /quit\n\n\
             TIP: All on/off commands toggle automatically when given no argument! Try `/help system`."
                .to_string(),
        );
    };

    match topic.as_str() {
        "prefixes" | "prefix" => (
            "FOUR Help — Prefixes & Slash Commands".to_string(),
            ">  <cmd>         Run in cmd (Enter: inline output, Shift+Enter: Windows Terminal)\n\
             >> <cmd>         Run in PowerShell\n\
             !> <cmd>         Run in cmd as Administrator (UAC)\n\
             !>> <cmd>        Run in PowerShell as Administrator (UAC)\n\
             !  <app>         Search apps and launch as Administrator (UAC)\n\
             =  <expr>        Calculator & units (`= 2^10`, `= 5 km to miles`)\n\
             /f <query>       File search via Everything (also /file)\n\
             /kill <name>     Kill a running process\n\
             /m               Media control (also /media, /pp, /next, /prev)\n\
             /g <query>       Web search (also /google, /yt, /youtube, /gh, /github, /w, /tr)"
                .to_string(),
        ),
        "keys" | "shortcuts" | "keymap" => (
            "FOUR Help — Keyboard Shortcuts".to_string(),
            "Alt+Space         Show / hide FOUR\n\
             Up / Down         Move selection (also Ctrl+P / Ctrl+N)\n\
             Enter             Primary action (launch, copy calc, run terminal)\n\
             Shift+Enter       Secondary action (open folder, inline shell output, help)\n\
             Ctrl+Shift+Enter  Run selected app or shell command as Administrator\n\
             Tab               Autocomplete /command or parameter\n\
             Ctrl+Backspace    Delete previous word\n\
             Ctrl+A / C / V / X  Select all / Copy / Paste / Cut (Ctrl+V attaches images!)\n\
             Esc               Close panel / clear text / clear image / hide FOUR"
                .to_string(),
        ),
        "shell" | "cmd" | "powershell" => (
            "FOUR Help — Shell Execution".to_string(),
            "• `> ipconfig`      Enter runs hidden and prints output right here\n\
             • `> ipconfig`      Shift+Enter opens Windows Terminal (cmd /k)\n\
             • `>> Get-Date`     PowerShell (Enter: inline, Shift+Enter: terminal)\n\
             • `!> sfc /scannow` Elevated Admin cmd (UAC prompt)\n\
             • `!>> ...`         Elevated Admin PowerShell (UAC prompt)"
                .to_string(),
        ),
        "search" | "web" => (
            "FOUR Help — Web Search Commands".to_string(),
            "• /g <query>   or /google <query>     Search Google\n\
             • /yt <query>  or /youtube <query>    Search YouTube\n\
             • /gh <query>  or /github <query>     Search GitHub\n\
             • /w <query>   or /wiki <query>       Search Wikipedia\n\
             • /tr <query>  or /translate <query>  Google Translate\n\n\
             Add custom `/commands` under `[search_engines]` in `/config`!"
                .to_string(),
        ),
        "image" | "images" => (
            "FOUR Help — Image Commands".to_string(),
            "Press Ctrl+V with a screenshot or copied image file to attach it, then run:\n\
             • /qr    Decode QR code (URL open/copy, WIFI: copy/connect)\n\
             • /lens  Copy to clipboard & open Google Lens in browser\n\
             • /ocr   Extract English/Indonesian text offline\n\
             • /save [name] [--dir <path>]  Save PNG to Pictures\\FOUR\n\
             • /copy  Copy image back to clipboard"
                .to_string(),
        ),
        "system" | "sys" => (
            "FOUR Help — System Controls (all on/off commands toggle when blank!)".to_string(),
            "• /vol [0-100|+10|-10]   Check or set speaker volume\n\
             • /mute [on|off]         Toggle or set speaker mute\n\
             • /mic [on|off]          Toggle or mute/unmute microphone\n\
             • /bright [0-100|+10|-10] Check or set laptop brightness\n\
             • /wifi [on|off]         Toggle or set Wi-Fi radio\n\
             • /bt [on|off]           Toggle or set Bluetooth radio\n\
             • /power [saver|balanced|high]  Switch power plan\n\
             • /lock · /sleep · /signout · /emptybin\n\
             • /restart [--now] · /shutdown [--now]\n\
             • /settings [wifi|bt|sound|display|battery|apps|update]"
                .to_string(),
        ),
        "media" => (
            "FOUR Help — Media Control".to_string(),
            "• /m or /media   Open Now Playing card (title, artist, source app, sessions)\n\
             • /pp            Toggle Play/Pause (also /play, /pause, /next, /prev)"
                .to_string(),
        ),
        other => {
            if let Some(spec) = find_spec(other) {
                (
                    format!("FOUR Help — /{}", spec.name),
                    spec.help_detail.to_string(),
                )
            } else {
                (
                    format!("FOUR Help — Unknown topic '{other}'"),
                    "No help topic matched. Try `/help` for overview, or:\n\
                     /help prefixes · /help keys · /help shell · /help search · /help image"
                        .to_string(),
                )
            }
        }
    }
}

pub fn find_spec(name: &str) -> Option<&'static CommandSpec> {
    let lower = name.trim_start_matches('/').to_ascii_lowercase();
    COMMANDS
        .iter()
        .find(|c| c.name == lower || c.aliases.iter().any(|a| *a == lower))
}

fn command_icon_tag(name: &str) -> &'static str {
    match name {
        "help" => "HELP",
        "file" => "DIR",
        "kill" => "KILL",
        "media" => "MEDIA",
        "config" | "settings" => "SETTINGS",
        "reload" => "REFRESH",
        "theme" => "PALETTE",
        "plugins" => "SPARK",
        "autostart" | "power" => "ZAP",
        "pp" => "PLAY",
        "next" => "NEXT",
        "prev" => "PREV",
        "qr" => "QR",
        "lens" => "CAMERA",
        "ocr" => "SCAN",
        "save" | "update" => "DOWNLOAD",
        "copy" => "COPY",
        "vol" => "VOL",
        "mute" => "MUTE",
        "mic" => "MIC",
        "bright" => "SUN",
        "wifi" => "WIFI",
        "bt" => "BT",
        "lock" => "LOCK",
        "sleep" => "MOON",
        "restart" => "REFRESH",
        "shutdown" | "quit" => "POWER",
        "signout" => "LOGOUT",
        "emptybin" => "TRASH",
        "debug" => "INFO",
        _ => "CMD",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_handles_overview_commands_with_or_without_slash_and_unknown() {
        let (title, body) = build_help_text(&CommandArgs::parse("/help"));
        assert!(title.contains("Overview"));
        assert!(body.contains("SLASH COMMANDS"));

        let (t2, b2) = build_help_text(&CommandArgs::parse("/help /save"));
        assert!(t2.contains("/save"));
        assert!(b2.contains("--dir"));

        let (t3, _) = build_help_text(&CommandArgs::parse("/help prefixes"));
        assert!(t3.contains("Prefixes"));

        let (t4, b4) = build_help_text(&CommandArgs::parse("/help nonexistent"));
        assert!(t4.contains("Unknown topic"));
        assert!(b4.contains("/help prefixes"));
    }

    #[test]
    fn tab_autocomplete_completes_commands_search_engines_and_params() {
        let engines = SearchEngine::defaults();
        let custom = vec!["catppuccin".to_string(), "tokyonight".to_string()];
        assert_eq!(
            autocomplete("/he", &engines, &custom),
            Some("/help ".to_string())
        );
        assert_eq!(
            autocomplete("/help pre", &engines, &custom),
            Some("/help prefixes".to_string())
        );
        assert_eq!(
            autocomplete("/theme da", &engines, &custom),
            Some("/theme dark".to_string())
        );
        assert_eq!(
            autocomplete("/theme ca", &engines, &custom),
            Some("/theme catppuccin".to_string())
        );
        assert_eq!(
            autocomplete("/yt", &engines, &custom),
            Some("/youtube ".to_string())
        );
        assert_eq!(
            autocomplete("/you", &engines, &custom),
            Some("/youtube ".to_string())
        );
    }
}

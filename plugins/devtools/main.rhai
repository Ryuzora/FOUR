// FOUR Plugin: Dev Tools (Rhai)
// Demonstrates multi-command Rhai plugins + built-in FOUR helpers.

fn on_query(ctx) {
    let cmd = ctx.cmd;
    let q = ctx.query;
    q.trim();

    if cmd == "uuid" {
        let u1 = uuid_v4();
        let u2 = uuid_v4();
        return [
            #{
                title: u1,
                subtitle: "UUID v4 (lowercase) · Enter = copy · Shift+Enter = paste",
                icon: "ZAP",
                primary: #{ type: "copy", value: u1 },
                secondary: #{ type: "paste", value: u1 }
            },
            #{
                title: u2.to_upper(),
                subtitle: "UUID v4 (UPPERCASE) · Enter = copy · Shift+Enter = paste",
                icon: "ZAP",
                primary: #{ type: "copy", value: u2.to_upper() },
                secondary: #{ type: "paste", value: u2.to_upper() }
            }
        ];
    }

    if cmd == "b64" {
        if q == "" {
            return [#{ title: "Type text after /b64 to encode...", subtitle: "Example: /b64 hello world", icon: "COPY" }];
        }
        let enc = b64_encode(q);
        return [#{
            title: enc,
            subtitle: `Base64 encoded (${enc.len()} chars) · Enter = copy · Shift+Enter = paste`,
            icon: "COPY",
            primary: #{ type: "copy", value: enc },
            secondary: #{ type: "paste", value: enc }
        }];
    }

    if cmd == "unb64" {
        if q == "" {
            return [#{ title: "Paste Base64 after /unb64 to decode...", subtitle: "Example: /unb64 aGVsbG8=", icon: "COPY" }];
        }
        let dec = b64_decode(q);
        if dec == "" {
            return [#{ title: "Invalid Base64 input", subtitle: "Check padding (=) or characters", icon: "INFO" }];
        }
        return [#{
            title: dec,
            subtitle: "Decoded UTF-8 text · Enter = copy · Shift+Enter = paste",
            icon: "COPY",
            primary: #{ type: "copy", value: dec },
            secondary: #{ type: "paste", value: dec }
        }];
    }

    if cmd == "slug" {
        if q == "" {
            return [#{ title: "Type text after /slug...", subtitle: "Example: /slug Hello World 2026", icon: "URL" }];
        }
        let words = q.to_lower().split(" ");
        let clean = [];
        for w in words {
            let t = w;
            t.trim();
            if t != "" { clean.push(t); }
        }
        let slug = "";
        for i in 0..clean.len() {
            if i > 0 { slug += "-"; }
            slug += clean[i];
        }
        return [#{
            title: slug,
            subtitle: "URL slug · Enter = copy · Shift+Enter = paste",
            icon: "URL",
            primary: #{ type: "copy", value: slug },
            secondary: #{ type: "paste", value: slug }
        }];
    }

    if cmd == "count" {
        let chars = q.len();
        let words = if q == "" { 0 } else { ctx.args.len() };
        let summary = `${chars} chars · ${words} words`;
        return [#{
            title: summary,
            subtitle: "Enter = copy summary",
            icon: "CALC",
            primary: #{ type: "copy", value: summary }
        }];
    }

    if cmd == "ts" {
        let secs = now_unix();
        let s_str = `${secs}`;
        let ms_str = `${secs * 1000}`;
        return [
            #{
                title: s_str,
                subtitle: "Current Unix timestamp (seconds) · Enter = copy · Shift+Enter = paste",
                icon: "INFO",
                primary: #{ type: "copy", value: s_str },
                secondary: #{ type: "paste", value: s_str }
            },
            #{
                title: ms_str,
                subtitle: "Current Unix timestamp (milliseconds) · Enter = copy · Shift+Enter = paste",
                icon: "INFO",
                primary: #{ type: "copy", value: ms_str },
                secondary: #{ type: "paste", value: ms_str }
            }
        ];
    }

    []
}

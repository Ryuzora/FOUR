// FOUR Plugin: Full Windows 11 Unicode 15.1 Emoji Picker (1,898 emojis)
// Reads `emojis.txt` inside this plugin folder via FOUR's sandboxed `read_plugin_file`.
// Enter = auto-paste into previous app · Shift+Enter = copy only

fn on_query(ctx) {
    let q = ctx.query;
    q.trim();
    q = q.to_lower();

    // Common chat aliases mapped to official Unicode names so `:lol`, `:hug`, `:pray`, etc. match immediately
    if q == "lol" || q == "haha" || q == "laugh" { q = "tears of joy"; }
    else if q == "hug" { q = "hugging"; }
    else if q == "pray" || q == "thanks" { q = "folded hands"; }
    else if q == "sob" || q == "cry" { q = "crying"; }
    else if q == "tada" { q = "party popper"; }
    else if q == "thumbsup" || q == "+1" { q = "thumbs up"; }
    else if q == "thumbsdown" || q == "-1" { q = "thumbs down"; }
    else if q == "100" { q = "hundred points"; }
    else if q == "lit" { q = "fire"; }
    else if q == "id" { q = "flag: indonesia"; }
    else if q == "jp" { q = "flag: japan"; }
    else if q == "us" { q = "flag: united states"; }

    let raw = read_plugin_file(ctx.plugin_dir, "emojis.txt");
    if raw == "" {
        return [#{
            title: "emojis.txt not found",
            subtitle: "Make sure emojis.txt is inside the emoji plugin folder",
            icon: "INFO"
        }];
    }

    let lines = raw.split("\n");
    let exact = [];
    let starts = [];
    let partial = [];
    let limit = 48;

    for line in lines {
        if line == "" { continue; }
        let parts = line.split("\t");
        if parts.len() < 2 { continue; }
        let ch = parts[0];
        let name = parts[1];
        let group = if parts.len() > 2 { parts[2] } else { "" };

        if q == "" {
            exact.push(#{
                title: `${ch}  ${name}`,
                subtitle: `${group}  ·  1,898 Unicode emojis · type to filter`,
                icon: "SPARK",
                primary: #{ type: "paste", value: ch },
                secondary: #{ type: "copy", value: ch }
            });
            if exact.len() >= limit { break; }
            continue;
        }

        let name_l = name.to_lower();
        if name_l == q {
            exact.push(#{
                title: `${ch}  ${name}`,
                subtitle: `${group}`,
                icon: "SPARK",
                primary: #{ type: "paste", value: ch },
                secondary: #{ type: "copy", value: ch }
            });
        } else if starts.len() < limit && name_l.starts_with(q) {
            starts.push(#{
                title: `${ch}  ${name}`,
                subtitle: `${group}`,
                icon: "SPARK",
                primary: #{ type: "paste", value: ch },
                secondary: #{ type: "copy", value: ch }
            });
        } else if partial.len() < limit && (name_l.contains(q) || group.contains(q)) {
            partial.push(#{
                title: `${ch}  ${name}`,
                subtitle: `${group}`,
                icon: "SPARK",
                primary: #{ type: "paste", value: ch },
                secondary: #{ type: "copy", value: ch }
            });
        }
    }

    let out = exact;
    for item in starts {
        if out.len() >= limit { break; }
        out.push(item);
    }
    for item in partial {
        if out.len() >= limit { break; }
        out.push(item);
    }
    out
}

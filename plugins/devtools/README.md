# Dev Tools Plugin (`devtools`)

Instant offline developer & text utilities powered by FOUR's sandboxed Rhai engine.

- **Tier:** Rhai (`main.rhai` — instant `< 1 ms`, 100% offline)
- **Commands:**
  - `/uuid` — Generate random UUID v4 (lowercase & UPPERCASE)
  - `/b64 <text>` — Base64 encode
  - `/unb64 <base64>` — Base64 decode
  - `/slug <title>` — Convert text to a URL-friendly slug
  - `/count <text>` (alias `/wc`) — Character & word count
  - `/ts` (alias `/unix`) — Current Unix timestamp in seconds & milliseconds
- **Controls:**
  - `Enter` — Copy result
  - `Shift+Enter` — Auto-paste result into the previous app
  - `Ctrl+Enter` — Show command help

## Install
Copy this `devtools/` folder into `%APPDATA%\FOUR\plugins\` (run `/plugins folder` inside FOUR).

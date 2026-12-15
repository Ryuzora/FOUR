# Git Quick Tools Plugin (`gitpush`)

A zero-code declarative plugin template showing how to create personal `/commands` in ~20 lines of `plugin.toml`.

- **Tier:** Declarative Custom Commands (`plugin.toml` only — zero scripting required)
- **Commands:**
  - `/gitpush <commit message>` (alias `/gp`) — Stages all changes, commits, and pushes in Windows Terminal
  - `/gitstatus` (alias `/gs`) — Shows `git status --short --branch` inside FOUR's scrollable Output Panel
- **Controls:**
  - `Enter` — Run command
  - `Shift+Enter` — Open plugin folder to edit `cwd` to your own repo path
  - `Ctrl+Enter` — Show command help

## Install & Configure
1. Copy this `gitpush/` folder into `%APPDATA%\FOUR\plugins\` (run `/plugins folder` inside FOUR).
2. Edit `cwd` in `plugin.toml` to point to your Git repository folder — FOUR reloads it live.

# Screen Color Picker Plugin (`colorpicker`)

Pick any pixel color from anywhere on your screen using a native Windows crosshair overlay and copy its `#RRGGBB` hex code.

- **Tier:** External PowerShell + `.NET` (`pick.ps1` — runs only on `Enter`, 0% idle CPU)
- **Commands:** `/color` (aliases `/pick`, `/eyedropper`)
- **Controls:**
  - `Enter` → Left-click any pixel on screen to copy `#RRGGBB` (also displays `rgb(...)` in the footer)
  - Right-click or `Esc` — Cancel without copying
  - `Shift+Enter` — Open plugin folder
  - `Ctrl+Enter` — Show command help

## Install
Copy this `colorpicker/` folder into `%APPDATA%\FOUR\plugins\` (run `/plugins folder` inside FOUR).

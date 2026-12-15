# YouTube Downloader for FOUR

Download YouTube videos or audio from FOUR. Uses [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## Install

Put the `yt-download` folder in `%APPDATA%\FOUR\plugins\`, reload FOUR, then run `/dlup` once.

## Commands

| Command | Aliases | What it does |
|---|---|---|
| `/dl <url>` | `/ytdl`, `/video` | Download video as MP4 (H.264, up to 1080p) |
| `/dlmax <url>` | | Download the highest quality available (MKV) |
| `/mp3 <url>` | `/dla`, `/audio` | Download audio only as MP3 |
| `/dlup` | | Install or update yt-dlp |
| `/dldir` | | Open the download folder |

Example: `/dl https://youtu.be/VIDEO_ID`

## Controls

| Key | Action |
|---|---|
| `Enter` | Run the command |
| `Shift+Enter` | Open the download folder (`/dldir`: open the plugin folder) |
| `Ctrl+Enter` | Show help for the command |

Progress shows in the terminal. Press `Ctrl+C` there to cancel.

## Requirements

- Windows 11 with `winget`
- yt-dlp, FFmpeg and Deno: `/dlup` installs yt-dlp through winget, which should bring in the other two

## Good to know

- Files are saved in `Downloads\FOUR`.
- Only YouTube links work.
- A video inside a playlist downloads only that video. A playlist link downloads only its first video.
- If downloads start failing, run `/dlup` and try again.
- Only download content you own or have permission to save.

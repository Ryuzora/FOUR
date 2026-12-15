# YouTube downloader for FOUR. All the real work is done by yt-dlp.
param(
    [string]$Mode,
    [string]$Url
)

function Stop-Here([string]$Message, [string]$Color = 'Yellow') {
    Write-Host ''
    Write-Host $Message -ForegroundColor $Color
    exit
}

# Pick up a fresh winget install without restarting FOUR.
$env:Path = @(
    $env:Path
    [Environment]::GetEnvironmentVariable('Path', 'Machine')
    [Environment]::GetEnvironmentVariable('Path', 'User')
) -join [IO.Path]::PathSeparator

if ($Mode -eq 'update') {
    # "winget install" also upgrades when yt-dlp is already installed.
    winget install --id yt-dlp.yt-dlp --exact
    Stop-Here 'Update check finished.' 'Green'
}

# Ask Windows for Downloads, in case the folder was moved.
$downloads = (New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path
$folder = Join-Path $downloads 'FOUR'
New-Item -ItemType Directory -Path $folder -Force | Out-Null

if ($Mode -eq 'folder') {
    Start-Process explorer.exe "`"$folder`""
    Stop-Here "Opened $folder" 'Green'
}

$Url = $Url.Trim()
if ($Url -notmatch '^https?://') { $Url = "https://$Url" }
if ($Url -notmatch '^https?://([\w-]+\.)*(youtube\.com|youtu\.be)/\S+$') {
    Stop-Here 'That is not a YouTube link. Example: /dl https://youtu.be/VIDEO_ID'
}
if (-not (Get-Command yt-dlp -ErrorAction SilentlyContinue)) {
    Stop-Here 'yt-dlp is not installed yet. Run /dlup first.'
}

$options = @(
    '--no-playlist'             # video inside a playlist: only that video
    '--playlist-items', '1'     # playlist or channel link: only the first video
    '--embed-metadata'
    '--paths', $folder
    '--output', '%(title).150B [%(id)s].%(ext)s'
)

switch ($Mode) {
    'video' {
        # H.264 + AAC in MP4, up to 1080p. "lang" keeps the original audio track.
        $options += '--format-sort', 'vcodec:h264,lang,res:1080,fps,acodec:aac'
        $options += '--merge-output-format', 'mp4', '--remux-video', 'mp4'
    }
    'max' {
        $options += '--merge-output-format', 'mkv'
    }
    'audio' {
        $options += '--extract-audio', '--audio-format', 'mp3', '--audio-quality', '0'
    }
    default { Stop-Here "Unknown mode: $Mode" }
}

yt-dlp @options -- $Url

if ($LASTEXITCODE -eq 0) {
    Stop-Here "Done. Saved in $folder" 'Green'
}
Stop-Here 'Download failed. Run /dlup to update yt-dlp, then try again.' 'Red'

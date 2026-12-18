param([switch]$StartAtLogin)
$ErrorActionPreference = 'Stop'
$destination = Join-Path $env:LOCALAPPDATA 'Programs\Still'
$program = Join-Path $destination 'still.exe'
if (Get-Process -Name still -ErrorAction SilentlyContinue) { throw 'Quit Still from its tray menu before installation.' }
New-Item -ItemType Directory -Path $destination -Force | Out-Null
foreach ($file in 'still.exe','ffmpeg.exe','README.md','LICENSE','OFL.txt','FFmpeg-LICENSE.txt','FFmpeg-README.txt') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $destination
}
$shell = New-Object -ComObject WScript.Shell
function New-StillShortcut([string]$folder,[string]$arguments) {
    $link = $shell.CreateShortcut((Join-Path $folder 'Still.lnk'))
    $link.TargetPath = $program
    $link.Arguments = $arguments
    $link.WorkingDirectory = $destination
    $link.Save()
}
New-StillShortcut ([Environment]::GetFolderPath('Programs')) ''
if ($StartAtLogin) { New-StillShortcut ([Environment]::GetFolderPath('Startup')) '--tray' }
Write-Output 'Still is available in the Start menu.'

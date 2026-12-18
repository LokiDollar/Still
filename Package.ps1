param([Parameter(Mandatory=$true)][string]$FFmpegDirectory)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
Push-Location $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
    $dir = Join-Path $root 'dist\Still'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Copy-Item -LiteralPath 'target\release\still.exe','README.md','LICENSE','Install.ps1','assets\OFL.txt' -Destination $dir
    Copy-Item -LiteralPath (Join-Path $FFmpegDirectory 'bin\ffmpeg.exe') -Destination $dir
    Copy-Item -LiteralPath (Join-Path $FFmpegDirectory 'LICENSE') -Destination (Join-Path $dir 'FFmpeg-LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $FFmpegDirectory 'README.txt') -Destination (Join-Path $dir 'FFmpeg-README.txt')
    Compress-Archive -LiteralPath $dir -DestinationPath 'dist\Still-Windows-x64.zip' -CompressionLevel Fastest -Force
} finally { Pop-Location }

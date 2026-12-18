param(
    [Parameter(Mandatory = $true)][string]$Compiler,
    [string]$CargoAbout = 'cargo-about'
)
$ErrorActionPreference = 'Stop'
$Compiler = (Get-Command $Compiler -CommandType Application).Source
$CargoAbout = (Get-Command $CargoAbout -CommandType Application).Source
Push-Location $PSScriptRoot
try {
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Could not read package metadata.' }
    $version = ($metadata.packages | Where-Object name -eq 'still').version
    cargo build --release --locked --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }

    New-Item -ItemType Directory -Force dist | Out-Null
    & $CargoAbout about generate --locked -c packaging/about.toml -o dist/THIRD-PARTY-NOTICES.html packaging/notices.hbs
    if ($LASTEXITCODE -ne 0) { throw 'Could not generate dependency notices.' }

    & $Compiler "/DStillVersion=$version" packaging/Still.iss
    if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
} finally {
    Pop-Location
}

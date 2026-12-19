# Dot-source this file to use Still's pinned Forge build in this shell.
# Keep it separate from any other tool named "forge" on PATH.
function Initialize-StillForge {
    $ErrorActionPreference = 'Stop'
    $version = 'v0.2.3'
    $asset = "forge-$version-x86_64-pc-windows-msvc.tar.gz"
    $sha256 = 'de69e94701b5cf0fde3437d897d19e08cc676c703d3a9f62cef120362ea42b91'
    $env:FORGE_HOME = Join-Path $PSScriptRoot ".tools\forge-$version"
    $env:FORGE_EXPERIMENTAL_WINDOWS = '1'
    $bin = Join-Path $env:FORGE_HOME 'bin'
    if (($env:Path -split ';')[0] -ne $bin) { $env:Path = "$bin;$env:Path" }
    if ((Test-Path -LiteralPath "$env:FORGE_HOME\.ready" -PathType Leaf) -and
        (Test-Path -LiteralPath "$bin\forge.exe" -PathType Leaf) -and
        (Test-Path -LiteralPath "$env:FORGE_HOME\backend\rustc_codegen_forge.dll" -PathType Leaf)) {
        return
    }

    New-Item -ItemType Directory -Force -Path $env:FORGE_HOME | Out-Null
    $archive = Join-Path $env:FORGE_HOME $asset
    curl.exe -q --proto '=https' -fsSL --retry 3 -o $archive "https://github.com/0xtlt/forge/releases/download/$version/$asset"
    if ($LASTEXITCODE -ne 0 -or (Get-FileHash $archive).Hash -ne $sha256) {
        throw 'Could not download and verify Forge.'
    }
    tar.exe -xzf $archive -C $env:FORGE_HOME
    if ($LASTEXITCODE -ne 0) { throw 'Could not extract Forge.' }
    & "$bin\forge.exe" setup --no-download
    if ($LASTEXITCODE -ne 0) { throw 'Forge setup failed. Check the Rust toolchain.' }
    New-Item -ItemType File -Force -Path "$env:FORGE_HOME\.ready" | Out-Null
}
Initialize-StillForge

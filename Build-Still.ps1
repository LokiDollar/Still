$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    . .\Use-Forge.ps1
    & "$env:FORGE_HOME\bin\forge.exe" build --release --locked --no-llvm-fallback --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Still build failed.' }
} finally {
    Pop-Location
}

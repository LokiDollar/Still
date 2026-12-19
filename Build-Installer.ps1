param(
    [string]$Compiler,
    [string]$CargoAbout = 'cargo-about',
    [string]$FFmpegArchive,
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'

function Get-VerifiedArchive([string[]]$Urls, $Path, $Sha256) {
    if (Test-Path -LiteralPath $Path -PathType Leaf) {
        if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Sha256) {
            throw "Checksum mismatch for $Path. Remove the stale file and retry."
        }
        return
    }
    foreach ($url in $Urls) {
        try {
            Write-Host "Downloading $url"
            Invoke-WebRequest -Uri $url -OutFile "$Path.part" -UseBasicParsing
            $actual = (Get-FileHash -LiteralPath "$Path.part" -Algorithm SHA256).Hash
            if ($actual -ne $Sha256) {
                throw "Checksum mismatch for $url (received $actual)."
            }
            Move-Item -LiteralPath "$Path.part" -Destination $Path
            return
        } catch {
            if ($url -eq $Urls[-1]) { throw }
            Write-Warning "$($_.Exception.Message) Trying another mirror."
        } finally {
            if (Test-Path -LiteralPath "$Path.part" -PathType Leaf) {
                Remove-Item -LiteralPath "$Path.part"
            }
        }
    }
}

Push-Location $PSScriptRoot
try {
    $CargoAbout = (Get-Command $CargoAbout -CommandType Application).Source
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Could not read package metadata.' }
    $version = ($metadata.packages | Where-Object name -eq 'still').version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a numeric Still release version.' }
    if (!$SkipBuild) {
        cargo build --release --locked --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
    }

    New-Item -ItemType Directory -Force dist, .tools | Out-Null
    & $CargoAbout about generate --locked -c packaging/about.toml -o dist/THIRD-PARTY-NOTICES.html packaging/notices.hbs
    if ($LASTEXITCODE -ne 0) { throw 'Could not generate dependency notices.' }

    if (!$Compiler) {
        $nsisUrls = @(
            'https://distfiles.macports.org/nsis/nsis-3.11.zip'
            'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.11/nsis-3.11.zip'
        )
        Get-VerifiedArchive $nsisUrls '.tools\nsis-3.11.zip' 'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1'
        Expand-Archive -LiteralPath .tools\nsis-3.11.zip -DestinationPath .tools -Force
        $Compiler = '.tools\nsis-3.11\makensis.exe'
    }
    $Compiler = (Get-Command $Compiler -CommandType Application).Source
    $sdk = Join-Path (Split-Path $Compiler) 'Examples\Plugin\nsis'
    if (!(Test-Path "$sdk\pluginapi.h")) { throw 'Use the full NSIS distribution including Examples\Plugin, or omit -Compiler.' }

    # A Unicode x86 plug-in skins NSIS's own controls, even on an x64 target.
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = & $vswhere -products '*' -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) { throw 'Install Visual Studio Build Tools with Desktop development with C++.' }
    $vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars32.bat'
    $installerTools = Split-Path $vswhere
    & cmd.exe /d /c "set ""PATH=$installerTools;%PATH%"" && call ""$vcvars"" >nul && cl /nologo /utf-8 /W4 /WX /O2 /MT /EHsc /LD /DUNICODE /D_UNICODE /I""$sdk"" /Fodist\Vista.obj packaging\Vista.cpp /link /nodefaultlib:libc.lib /implib:dist\Vista.lib /out:dist\Vista.dll /libpath:""$sdk"" pluginapi-x86-unicode.lib user32.lib gdi32.lib gdiplus.lib comctl32.lib dwmapi.lib"
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the setup UI.' }

    $name = 'ffmpeg-9.1-essentials_build'
    if (!$FFmpegArchive) { $FFmpegArchive = ".tools\$name.zip" }
    Get-VerifiedArchive "https://github.com/GyanD/codexffmpeg/releases/download/9.1/$name.zip" $FFmpegArchive 'b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd'
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $FFmpegArchive).Path)
    try {
        $outputs = @{ 'bin/ffmpeg.exe' = 'ffmpeg.exe'; 'LICENSE' = 'FFmpeg-LICENSE.txt'; 'README.txt' = 'FFmpeg-README.txt' }
        foreach ($file in $outputs.Keys) {
            $entry = $zip.GetEntry("$name/$file")
            $output = Join-Path "$PSScriptRoot\dist" $outputs[$file]
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $output, $true)
        }
    } finally {
        $zip.Dispose()
    }

    & $Compiler /INPUTCHARSET UTF8 /WX "/DStillVersion=$version" packaging/Still.nsi
    if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
} finally {
    Pop-Location
}

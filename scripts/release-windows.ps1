# Release build for Windows x64.
#
# Builds the frontend, builds ffplayout in release mode (frontend gets embedded
# into the binary), and assembles a portable distribution folder with the CEF
# runtime and a bundled FFmpeg. Optionally zips the result.
#
# Several FFmpeg variants can be built in one run; the frontend and cargo
# build happen once and every variant only assembles its own bundle:
#
# Usage (from the repository root or anywhere):
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 -Variant standard
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 -Variant nvenc12
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 -Variant standard,nvenc12
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 -FfmpegBin "C:\path\to\ffmpeg\bin" -SkipZip
param(
    # Folder containing ffmpeg.exe / ffprobe.exe and their DLLs to bundle.
    # Only valid together with a single variant; variants otherwise pick
    # their FFmpeg folder from the table below.
    [string]$FfmpegBin = "",
    # Comma-separated FFmpeg variants to build. "standard" needs an NVIDIA
    # driver of 610 or newer (NVENC API 13.1), "nvenc12" targets older
    # drivers (NVENC API 12.2) and bundles the repo's ffmpeg-nvenc12 folder.
    # When omitted, an interactive picker asks which variants to build.
    [string]$Variant = "",
    # Output folder for the distribution (relative to the repository root).
    [string]$OutputDir = "dist",
    # Skip the frontend build (use the existing frontend/dist as-is).
    [switch]$SkipFrontend,
    # Skip the cargo release build (reuse the existing target/release binaries).
    [switch]$SkipCargo,
    # Do not create the .zip archive at the end.
    [switch]$SkipZip,
    # Skip the per-bundle smoke test.
    [switch]$SkipSmoke
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root

# Known FFmpeg variants with the folder their binaries are bundled from.
$variantTargets = @{
    "standard" = "C:\ffmpeg\ffmpeg-n9.0-latest-win64-gpl-shared-9.0\bin"
    "nvenc12"  = Join-Path $root "ffmpeg-nvenc12"
}

# CEF runtime files that must sit next to ffplayout.exe (see target/release).
$cefFiles = @(
    "libcef.dll",
    "chrome_elf.dll",
    "chrome_100_percent.pak",
    "chrome_200_percent.pak",
    "resources.pak",
    "icudtl.dat",
    "v8_context_snapshot.bin",
    "d3dcompiler_47.dll",
    "dxcompiler.dll",
    "vk_swiftshader.dll",
    "vk_swiftshader_icd.json",
    "vulkan-1.dll",
    "CREDITS.html"
)

function Invoke-Step {
    param([string]$Name, [scriptblock]$Action)

    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Action
}

function Copy-RequiredFile {
    param([string]$Source, [string]$Destination)

    if (-not (Test-Path -LiteralPath $Source)) {
        throw "Required file not found: $Source"
    }

    Copy-Item -LiteralPath $Source -Destination $Destination
}

try {
    # Read the workspace version from the root Cargo.toml.
    $versionLine = Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1
    if (-not $versionLine) {
        throw "Could not read the version from Cargo.toml"
    }

    $version = $versionLine.Matches[0].Groups[1].Value
    $release = Join-Path $root "target\release"

    # Interactive selection, so a plain run asks which variants to build.
    # -Variant stays available for non-interactive runs.
    if (-not $Variant) {
        $names = @($variantTargets.Keys | Sort-Object)

        Write-Host ""
        Write-Host "Select the FFmpeg variant(s) to build:" -ForegroundColor Green

        for ($index = 0; $index -lt $names.Count; $index++) {
            Write-Host ("  [{0}] {1}" -f ($index + 1), $names[$index])
            Write-Host ("      {0}" -f $variantTargets[$names[$index]]) -ForegroundColor DarkGray
        }

        Write-Host ("  [{0}] all" -f ($names.Count + 1))

        $selection = (Read-Host "Choice (number, name, comma list; empty = standard)").Trim()

        if (-not $selection) {
            $Variant = "standard"
        } else {
            $picked = @()

            foreach ($token in $selection.Split(',')) {
                $token = $token.Trim()

                if ($token -match '^\d+$') {
                    $pickIndex = [int]$token - 1

                    if ($pickIndex -eq $names.Count) {
                        $picked += $names
                    } elseif ($pickIndex -ge 0 -and $pickIndex -lt $names.Count) {
                        $picked += $names[$pickIndex]
                    } else {
                        throw "Invalid selection number: $token"
                    }
                } elseif ($variantTargets.ContainsKey($token.ToLowerInvariant())) {
                    $picked += $token.ToLowerInvariant()
                } else {
                    throw "Unknown variant: $token"
                }
            }

            $Variant = ($picked | Select-Object -Unique) -join ','
        }
    }

    $variantList = $Variant.Split(',') | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ }

    if (-not $variantList) {
        $variantList = @("standard")
    }

    foreach ($name in $variantList) {
        if (-not $variantTargets.ContainsKey($name)) {
            throw "Unknown variant '$name'. Known variants: $($variantTargets.Keys -join ', ')"
        }
    }

    if ($FfmpegBin -and $variantList.Count -gt 1) {
        throw "-FfmpegBin can only override the FFmpeg folder of a single variant build"
    }

    if ($FfmpegBin) {
        $variantTargets[$variantList[0]] = $FfmpegBin
    }

    Write-Host "Building ffplayout $version (windows-x64, variants: $($variantList -join ', '))" -ForegroundColor Green

    foreach ($name in $variantList) {
        if (-not (Test-Path -LiteralPath $variantTargets[$name])) {
            throw "FFmpeg folder for variant '$name' not found: $($variantTargets[$name]) (pass -FfmpegBin)"
        }
    }

    Invoke-Step "Building frontend (npm run build)" {
        if ($SkipFrontend) {
            Write-Host "    skipped" -ForegroundColor Yellow
            return
        }

        Push-Location (Join-Path $root "frontend")
        try {
            npm run build
            if ($LASTEXITCODE -ne 0) {
                throw "npm run build failed"
            }
        } finally {
            Pop-Location
        }
    }

    Invoke-Step "Building ffplayout (cargo build --locked --release)" {
        if ($SkipCargo) {
            Write-Host "    skipped" -ForegroundColor Yellow
            return
        }

        cargo build --locked --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed"
        }
    }

    foreach ($variant in $variantList) {
        $ffmpegBin = $variantTargets[$variant]

        # "standard" is the plain bundle and keeps the unsuffixed name.
        $suffix = if ($variant -ne "standard") { "-$variant" } else { "" }
        $stage = Join-Path $root "$OutputDir\ffplayout-$version-windows-x64$suffix"

        Invoke-Step "Assembling $stage" {
            # Stop any ffplayout instance running from the stage folder (e.g. a
            # leftover smoke test) so the folder can be replaced.
            Get-Process ffplayout* -ErrorAction SilentlyContinue | Where-Object {
                $_.Path -and $_.Path.StartsWith($stage, [System.StringComparison]::OrdinalIgnoreCase)
            } | ForEach-Object {
                Write-Host "    stopping leftover process $($_.Id) ($($_.Path))"
                Stop-Process -Id $_.Id -Force
            }

            Start-Sleep -Seconds 1

            if (Test-Path -LiteralPath $stage) {
                Remove-Item -LiteralPath $stage -Recurse -Force
            }

            New-Item -ItemType Directory -Force -Path $stage, (Join-Path $stage "assets") | Out-Null

            # Server and CEF helper binaries.
            Copy-RequiredFile (Join-Path $release "ffplayout.exe") $stage
            Copy-RequiredFile (Join-Path $release "ffplayout_cef_helper.exe") $stage

            # CEF runtime files and locales.
            foreach ($file in $cefFiles) {
                Copy-RequiredFile (Join-Path $release $file) $stage
            }

            Copy-Item -LiteralPath (Join-Path $release "locales") -Destination $stage -Recurse

            # Bundled FFmpeg, directly next to ffplayout.exe: the server links the
            # FFmpeg shared libraries itself, and spawned ffmpeg.exe/ffprobe.exe
            # are found in the same folder without any PATH changes.
            foreach ($exe in @("ffmpeg.exe", "ffprobe.exe")) {
                Copy-RequiredFile (Join-Path $ffmpegBin $exe) $stage
            }

            Get-ChildItem -LiteralPath $ffmpegBin -Filter "*.dll" | ForEach-Object {
                Copy-Item -LiteralPath $_.FullName -Destination $stage
            }

            Copy-RequiredFile (Join-Path $root "LICENSE") $stage
        }

        Invoke-Step "Writing start.bat and README.txt" {
            $startBat = @'
@echo off
rem FFplayout launcher - run this to start the server.
rem The web UI is then available at:  http://<this-pc-ip>:8787

cd /d "%~dp0"

rem Listen on all interfaces so other PCs in the LAN can reach the UI.
rem Change 0.0.0.0 to 127.0.0.1 to keep the UI local to this machine only.
ffplayout.exe --listen 0.0.0.0:8787 %*

pause
'@

            $variantTitle = if ($variant -ne "standard") { " - $variant FFmpeg variant" } else { "" }

            $variantNote = if ($variant -eq "nvenc12") {
                @"

VARIANT NOTES
-------------
This bundle ships an FFmpeg build compiled against NVIDIA Video Codec SDK
12.2. Use it on machines whose NVIDIA driver exposes NVENC API 12.2
(drivers 527.41 up to 58x, for example driver 553.24 with a Quadro P2000).
Servers with driver 610 or newer should use the standard bundle instead,
which requires NVENC API 13.1.
"@
            } else {
                ""
            }

            $readme = @"
FFplayout $version - Windows x64 (portable build)$variantTitle
==============================================

WHAT IS IN HERE
---------------
ffplayout.exe            playout server + web UI (frontend is embedded, nothing else to install)
ffplayout_cef_helper.exe helper process for HTML graphics rendering (CEF)
libcef.dll + .pak/.dat/  Chromium Embedded Framework runtime files required at runtime
locales\                 CEF locale files
ffmpeg.exe / ffprobe.exe bundled FFmpeg (plus its DLLs, in this same folder)
assets\                  database folder - ffplayout.db is created here on first run
start.bat                double-click this to start the server

QUICK START
-----------$variantNote
1. Copy this whole folder to the target PC (any location, no installer needed).
2. Double-click start.bat.
   - On first start Windows may ask for network access - click "Allow" so
     other PCs can reach the UI.
3. Open http://localhost:8787 (or http://<this-pc-ip>:8787 from another PC).
4. Complete the first-run setup in the browser:
   it creates the admin user and lets you choose the media folder.
5. Log in and configure your channels in the web UI.

NOTES
-----
- The server listens on 0.0.0.0:8787 (all interfaces). To restrict the UI to
  the local machine only, edit start.bat and change 0.0.0.0 to 127.0.0.1.
- The database lives in assets\ffplayout.db. Back up this file to keep your
  settings; delete it to go back to the first-run setup.
- ffmpeg and ffprobe are bundled in this folder; all required DLLs sit next
  to ffplayout.exe, so starting ffplayout.exe directly also works.
- All channel settings (media/storage paths, playlists, logs) are stored in
  the database, so absolute paths must point to locations that exist on the
  machine running ffplayout.
- To move an existing configuration from another installation, copy that
  installation's assets\ffplayout.db into the assets\ folder here, then fix
  the paths in the web UI (Settings) if the drive letters differ.

COMMAND LINE
------------
All options are also available directly, e.g.:

  ffplayout.exe --help
  ffplayout.exe --listen 127.0.0.1:8787 --db assets\ffplayout.db
  ffplayout.exe --list-channels
"@

            # CRLF line endings so the .bat file works everywhere.
            $startBat -replace "`n", "`r`n" | Set-Content -LiteralPath (Join-Path $stage "start.bat") -Encoding Ascii
            $readme -replace "`n", "`r`n" | Set-Content -LiteralPath (Join-Path $stage "README.txt") -Encoding Ascii
        }

        if (-not $SkipSmoke) {
            Invoke-Step "Smoke test (start the bundle and check the web UI)" {
                $port = 18787
                $exe = Join-Path $stage "ffplayout.exe"
                $outLog = Join-Path $env:TEMP "ffp_dist_out.log"
                $errLog = Join-Path $env:TEMP "ffp_dist_err.log"

                $proc = Start-Process -FilePath $exe `
                    -ArgumentList "--listen", "127.0.0.1:$port", "--log-to-console" `
                    -WorkingDirectory $stage -PassThru -WindowStyle Hidden `
                    -RedirectStandardOutput $outLog -RedirectStandardError $errLog

                # First start can be slow (antivirus scans the freshly copied
                # binaries), so poll for a while instead of a fixed sleep.
                $ready = $false
                for ($attempt = 0; $attempt -lt 30; $attempt++) {
                    if ($proc.HasExited) {
                        break
                    }

                    try {
                        $response = Invoke-WebRequest -Uri "http://127.0.0.1:$port/" -UseBasicParsing -TimeoutSec 5
                        $ready = $true
                        Write-Host "    web UI responded with HTTP $($response.StatusCode)"
                        break
                    } catch {
                        Start-Sleep -Seconds 2
                    }
                }

                Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue

                if (-not $ready) {
                    if ($proc.HasExited) {
                        throw "Smoke test failed: ffplayout.exe exited with code $($proc.ExitCode)"
                    }

                    throw "Smoke test failed: the web UI did not answer within 60 seconds"
                }

                # Give the killed process a moment to release its file handles, then
                # remove the database created by the smoke test so the first real run
                # starts with the setup wizard.
                Start-Sleep -Seconds 2

                foreach ($name in @("ffplayout.db", "ffplayout.db-wal", "ffplayout.db-shm")) {
                    $dbFile = Join-Path $stage "assets\$name"
                    for ($try = 0; $try -lt 5 -and (Test-Path -LiteralPath $dbFile); $try++) {
                        Remove-Item -LiteralPath $dbFile -Force -ErrorAction SilentlyContinue
                        Start-Sleep -Seconds 1
                    }
                }
            }
        }

        if (-not $SkipZip) {
            Invoke-Step "Creating zip archive" {
                $zip = Join-Path $root "$OutputDir\ffplayout-$version-windows-x64$suffix.zip"
                Compress-Archive -LiteralPath $stage -DestinationPath $zip -CompressionLevel Optimal -Force
                Write-Host "    $zip"
            }
        }

        $size = (Get-ChildItem -Recurse -LiteralPath $stage | Measure-Object Length -Sum).Sum
        Write-Host ("Done: {0}  ({1:N1} MB)" -f $stage, ($size / 1MB)) -ForegroundColor Green
    }
} finally {
    Pop-Location
}

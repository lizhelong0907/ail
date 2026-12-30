# AIL one-command installer for Windows (Windows PowerShell 5.1+ / PowerShell 7+).
# Local:   .\install.ps1 -Local [path\to\ail.exe]
# Release: .\install.ps1 -Version 0.1.0   (GitHub origin, built-in repo, or -ReleaseUrl / AIL_RELEASE_BASE_URL)
$ErrorActionPreference = 'Stop'

function Get-Sha256Hex([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try { $bytes = $sha.ComputeHash($stream) } finally { $stream.Dispose() }
        return ([System.BitConverter]::ToString($bytes) -replace '-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
}

function Show-Usage {
    @'
Usage: install.ps1 [options]

Install the AIL compiler/interpreter as a single ail.exe binary.

Options:
  -Local [BINARY]      Install a local build (default: .\target\release\ail.exe;
                       builds with cargo if that binary is missing).
  -Binary PATH         Explicit local binary path (implies -Local).
  -Source              Build from the current checkout with cargo, then install.
  -Version VERSION     Release version to install (e.g. 0.1.0 or v0.1.0).
  -Prefix DIR          Install into DIR\bin (default: %LOCALAPPDATA%\ail\bin).
  -InstallDir DIR      Exact install directory (AIL_INSTALL_DIR overrides).
  -Sha256 HEX          Expected sha256 for the release zip (optional;
                       SHA256SUMS is downloaded and checked by default).
  -ReleaseUrl URL      Base URL of releases (default: GitHub origin, or
                       AIL_RELEASE_BASE_URL). Layout: URL/vX.Y.Z/<asset>.
  -NoPath              Do not update the user PATH environment variable.
  -Help                Show this help.

Environment:
  AIL_VERSION, AIL_INSTALL_DIR, AIL_PREFIX, AIL_SHA256,
  AIL_RELEASE_BASE_URL, AIL_LOCAL_BIN, AIL_NO_PATH_UPDATE.
'@ | Write-Host
}

$Local = $false
$Source = $false
$NoPath = ($env:AIL_NO_PATH_UPDATE -eq '1')
$Binary = $env:AIL_LOCAL_BIN
$Version = $env:AIL_VERSION
$Prefix = $env:AIL_PREFIX
$InstallDir = $env:AIL_INSTALL_DIR
$Sha256 = $env:AIL_SHA256
$ReleaseBase = $env:AIL_RELEASE_BASE_URL

$i = 0
while ($i -lt $args.Count) {
    $a = [string]$args[$i]
    switch ($a) {
        { $_ -in @('-h', '--help', '-Help', '/?') } { Show-Usage; exit 0 }
        { $_ -in @('-Local', '--local', '-FromLocal') } {
            $Local = $true
            if ($i + 1 -lt $args.Count) {
                $next = [string]$args[$i + 1]
                if ($next -and -not $next.StartsWith('-')) { $Binary = $next; $i++ }
            }
        }
        { $_ -in @('-Binary', '--binary') } {
            if ($i + 1 -ge $args.Count) { throw '-Binary needs a value' }
            $i++; $Binary = [string]$args[$i]; $Local = $true
        }
        { $_ -in @('-Source', '--source') } { $Source = $true }
        { $_ -in @('-Version', '--version') } {
            if ($i + 1 -ge $args.Count) { throw '-Version needs a value' }
            $i++; $Version = [string]$args[$i]
        }
        { $_ -in @('-Prefix', '--prefix') } {
            if ($i + 1 -ge $args.Count) { throw '-Prefix needs a value' }
            $i++; $Prefix = [string]$args[$i]
        }
        { $_ -in @('-InstallDir', '--install-dir') } {
            if ($i + 1 -ge $args.Count) { throw '-InstallDir needs a value' }
            $i++; $InstallDir = [string]$args[$i]
        }
        { $_ -in @('-Sha256', '--sha256') } {
            if ($i + 1 -ge $args.Count) { throw '-Sha256 needs a value' }
            $i++; $Sha256 = [string]$args[$i]
        }
        { $_ -in @('-ReleaseUrl', '--release-url') } {
            if ($i + 1 -ge $args.Count) { throw '-ReleaseUrl needs a value' }
            $i++; $ReleaseBase = [string]$args[$i]
        }
        { $_ -in @('-NoPath', '--no-path') } { $NoPath = $true }
        default { throw "unknown option: $a (try -Help)" }
    }
    $i++
}

$ScriptDir = ''
if ($PSScriptRoot) { $ScriptDir = $PSScriptRoot }
elseif ($MyInvocation.MyCommand.Path) { $ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path }

if (-not ($env:OS -eq 'Windows_NT' -or [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT)) {
    throw 'install.ps1 supports Windows; use install.sh on Linux/macOS'
}

if (-not $InstallDir) {
    if ($Prefix) { $InstallDir = Join-Path $Prefix 'bin' }
    elseif ($env:LOCALAPPDATA) { $InstallDir = Join-Path $env:LOCALAPPDATA 'ail\bin' }
    elseif ($env:USERPROFILE) { $InstallDir = Join-Path $env:USERPROFILE 'ail\bin' }
    else { throw 'cannot determine install directory; pass -InstallDir or -Prefix' }
}

$Tmp = Join-Path ([IO.Path]::GetTempPath()) ('ail-install-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $Tmp | Out-Null
try {
    $Src = ''
    $ToolchainSrc = ''
    if ($Local -or $Source -or $Binary) {
        if ($Binary) {
            $Src = $Binary
        } else {
            $candidate = if ($ScriptDir) { Join-Path $ScriptDir 'target\release\ail.exe' } else { '' }
            if ($Source -or -not $candidate -or -not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
                $manifest = if ($ScriptDir) { Join-Path $ScriptDir 'Cargo.toml' } else { '' }
                if (-not $manifest -or -not (Test-Path -LiteralPath $manifest -PathType Leaf)) {
                    throw "no Cargo.toml in '$ScriptDir'; pass -Local PATH"
                }
                if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
                    throw 'cargo is required to build from source (or pass -Local PATH)'
                }
                Write-Host 'building ail (release)...'
                Push-Location $ScriptDir
                try {
                    & cargo build --release
                    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
                } finally { Pop-Location }
                $Src = $candidate
            } else {
                $Src = $candidate
            }
        }
        if (-not (Test-Path -LiteralPath $Src -PathType Leaf)) { throw "local binary not found: $Src" }
    } else {
        $arch = $env:PROCESSOR_ARCHITECTURE
        if (-not $arch) { $arch = $env:PROCESSOR_ARCHITEW6432 }
        if ($arch -eq 'AMD64') {
            $Name = 'windows-x86_64'
        } else {
            throw "unsupported architecture '$arch'; no prebuilt Windows release (use -Source/-Local from a checkout)"
        }

        if (-not $ReleaseBase -and $ScriptDir -and (Test-Path -LiteralPath (Join-Path $ScriptDir '.git')) -and (Get-Command git -ErrorAction SilentlyContinue)) {
            $origin = ''
            try { $origin = (& git -C $ScriptDir remote get-url origin 2>$null | Select-Object -First 1) } catch { $origin = '' }
            if ($origin -and $LASTEXITCODE -eq 0) {
                $repo = $null
                if ($origin -match '^https://github\.com/([^/]+/[^/]+?)(?:\.git)?/?$') { $repo = $Matches[1] }
                elseif ($origin -match '^git@github\.com:([^/]+/[^/]+?)(?:\.git)?/?$') { $repo = $Matches[1] }
                if ($repo) { $ReleaseBase = "https://github.com/$repo/releases/download" }
            }
        }
        if (-not $ReleaseBase) {
            $ReleaseBase = 'https://github.com/lizhelong0907/ail/releases/download'
        }

        if (-not $Version -and $ScriptDir) {
            $manifest = Join-Path $ScriptDir 'Cargo.toml'
            if (Test-Path -LiteralPath $manifest -PathType Leaf) {
                $m = Select-String -Path $manifest -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
                if ($m) { $Version = $m.Matches[0].Groups[1].Value }
            }
        }
        if (-not $Version) { throw 'release version required: pass -Version 0.1.0 or set AIL_VERSION' }
        $ver = $Version.TrimStart('v', 'V')
        $tag = "v$ver"
        $asset = "ail-$tag-$Name.zip"
        $base = $ReleaseBase.TrimEnd('/')
        $url = "$base/$tag/$asset"
        $zip = Join-Path $Tmp $asset

        Write-Host "downloading $url..."
        try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch {}
        try {
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $zip
        } catch {
            throw "download failed: $url ($($_.Exception.Message))"
        }

        if (-not $Sha256) {
            $sumsUrl = "$base/$tag/SHA256SUMS"
            $sumsFile = Join-Path $Tmp 'SHA256SUMS'
            try {
                Invoke-WebRequest -UseBasicParsing -Uri $sumsUrl -OutFile $sumsFile
            } catch {
                throw "cannot download checksums: $sumsUrl ($($_.Exception.Message))"
            }
            foreach ($line in (Get-Content -LiteralPath $sumsFile)) {
                if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$' -and $Matches[2] -eq $asset) {
                    $Sha256 = $Matches[1]; break
                }
            }
            if (-not $Sha256) { throw "no checksum entry for $asset in SHA256SUMS" }
        }
        $got = Get-Sha256Hex $zip
        if ($got.ToLowerInvariant() -ne $Sha256.ToLowerInvariant()) {
            throw "sha256 mismatch for $asset (expected $Sha256, got $got)"
        }
        $Extract = Join-Path $Tmp 'extract'
        New-Item -ItemType Directory -Force -Path $Extract | Out-Null
        try {
            Add-Type -AssemblyName System.IO.Compression.FileSystem -ErrorAction SilentlyContinue
            [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, $Extract)
        } catch { throw "cannot extract $asset ($($_.Exception.Message))" }
        $Src = Join-Path $Extract 'ail.exe'
        if (-not (Test-Path -LiteralPath $Src -PathType Leaf)) { throw "$asset did not contain ail.exe" }
        $ToolchainSrc = Join-Path $Extract 'toolchain'
    }

    # Bundled Rust toolchain (release archives): install next to bin so `ail build` works
    # without a Rust toolchain on PATH (found at <install_dir>/../toolchain).
    if ($ToolchainSrc -and (Test-Path -LiteralPath $ToolchainSrc -PathType Container)) {
        $ToolchainDest = Join-Path (Split-Path $InstallDir -Parent) 'toolchain'
        $ToolchainTmp = $ToolchainDest + '.tmp.' + $PID
        Remove-Item -Recurse -Force -LiteralPath $ToolchainTmp -ErrorAction SilentlyContinue
        Copy-Item -Recurse -Force -LiteralPath $ToolchainSrc -Destination $ToolchainTmp
        Remove-Item -Recurse -Force -LiteralPath $ToolchainDest -ErrorAction SilentlyContinue
        Move-Item -LiteralPath $ToolchainTmp -Destination $ToolchainDest
        Write-Host "installed toolchain: $ToolchainDest (ail build no longer needs a Rust install)"
    }

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    $Dest = Join-Path $InstallDir 'ail.exe'
    $TmpDest = Join-Path $InstallDir ('.ail.install.' + $PID + '.exe')
    Copy-Item -LiteralPath $Src -Destination $TmpDest -Force
    try { Move-Item -LiteralPath $TmpDest -Destination $Dest -Force }
    catch {
        Remove-Item -LiteralPath $TmpDest -Force -ErrorAction SilentlyContinue
        throw "cannot install to $Dest ($($_.Exception.Message)); close any running ail.exe and retry"
    }
    $info = @()
    try { $info = @(& $Dest --version 2>$null) } catch { $info = @() }
    $infoText = ($info -join ' ').Trim()
    if ($LASTEXITCODE -ne 0 -or -not $infoText) { throw "installed binary failed to run: $Dest" }
    Write-Host "installed: $Dest ($infoText)"

    if (-not $NoPath) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $parts = @()
        if ($userPath) { $parts = @($userPath -split ';' | Where-Object { $_ -ne '' }) }
        if ($parts -notcontains $InstallDir) {
            $newPath = (@($parts) + $InstallDir) -join ';'
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
            $env:Path = $env:Path + ';' + $InstallDir
            Write-Host "added $InstallDir to user PATH (open a new terminal to use it)"
        }
    } else {
        $inPath = (($env:Path -split ';') -contains $InstallDir)
        if (-not $inPath) {
            Write-Host "note: $InstallDir is not in PATH; add it with: `$env:Path = `"$InstallDir;`$env:Path`""
        }
    }
} catch {
    Write-Error ("install.ps1: " + $_.Exception.Message)
    exit 1
} finally {
    Remove-Item -LiteralPath $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}

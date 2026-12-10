# Installs a prebuilt Steno release on Windows, after checking that it is the published package:
# its SHA-256 is listed in the release's SHA256SUMS, signed with the release key. The maintainer
# signs on their own computer (scripts/sign-release.sh), after checking that each package was
# built by this repository's Release workflow from the matching tag. Same checks as
# scripts/install.sh; the in-app update does them in Rust (crates/steno-core/src/updates/windows.rs).
#
#   powershell -ExecutionPolicy Bypass -File install.ps1            # latest release
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Version 0.12.0
#
# Windows 10 or 11, x64. The installer is per user (no administrator prompt) and carries no
# Authenticode signature (docs/decisions.md, D-005): this script is what checks it.
#
# The signature is checked with ssh-keygen (OpenSSH 8.1 or later): Windows' own OpenSSH Client
# (an optional feature, present by default on recent Windows), or the one that comes with Git for
# Windows. Each one found is tried; it must accept the release's signature AND refuse the same
# signature over altered data, so that a tool that does not really verify is never trusted.
# Without a working ssh-keygen nothing is installed: the script says how to get one.
#
# Kept to ASCII and to Windows PowerShell 5.1: that version reads a script without a byte order
# mark in the system's code page.

[CmdletBinding()]
param([string]$Version = '')

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
# Invoke-WebRequest is many times slower while it draws a progress bar.
$ProgressPreference = 'SilentlyContinue'

$Repo = 'NakileSolutions/Steno'
# Release keys: the key lines of crates/steno-core/release-signers (a test keeps them identical).
$ReleaseSigners = 'contact@getsteno.app namespaces="git,steno-release" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMAIevH2R7H67cal0qhf8Mq2mCukK9br0G6TkfNgHbws'
$Namespace = 'steno-release'

function Stop-Install([string]$Message) {
    throw "Error: $Message"
}

# Version: X.Y.Z only (no suffix: there is no pre-release channel).
function Test-ReleaseVersion([string]$Value) {
    return $Value -match '^[0-9]+\.[0-9]+\.[0-9]+$'
}

# Release asset name of the Windows installer (.github/workflows/release.yml).
function Get-InstallerName([string]$Value) {
    return "Steno-$Value-windows-x64-setup.exe"
}

# The SHA-256 that the signed SHA256SUMS text gives for $File: exactly one line
# "<64 lowercase hex>  <file>", as sha256sum writes it.
function Get-ListedHash([string]$Sums, [string]$File) {
    $found = @()
    foreach ($line in ($Sums -split "`n")) {
        $line = $line.TrimEnd("`r")
        $parts = $line -split '  ', 2
        if ($parts.Count -eq 2 -and $parts[1] -ceq $File) {
            $found += $parts[0]
        }
    }
    if ($found.Count -ne 1 -or $found[0] -cnotmatch '^[0-9a-f]{64}$') {
        Stop-Install "verification failed: $File is not listed once in the signed SHA256SUMS. Nothing was installed."
    }
    return $found[0]
}

# Runs $Exe with $Arguments, $InputBytes as its standard input byte for byte (a PowerShell pipe
# would re-encode the text). Returns the exit code and the output.
function Invoke-WithInput([string]$Exe, [string]$Arguments, [byte[]]$InputBytes) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $out = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEndAsync()
    try {
        $p.StandardInput.BaseStream.Write($InputBytes, 0, $InputBytes.Length)
        $p.StandardInput.Close()
    } catch {
        # The tool exited without reading its input: its exit code says why.
    }
    $p.WaitForExit()
    return @{ Code = $p.ExitCode; Output = ($out.Result + $err.Result) }
}

# ssh-keygen programs to try: on the PATH, Windows' OpenSSH Client, Git for Windows.
function Get-SshKeygenCandidates {
    $list = @()
    foreach ($c in @(Get-Command ssh-keygen -CommandType Application -All -ErrorAction SilentlyContinue)) {
        $list += $c.Source
    }
    $dirs = @()
    if ($env:SystemRoot) { $dirs += (Join-Path $env:SystemRoot 'System32\OpenSSH') }
    foreach ($root in @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramW6432)) {
        if ($root) { $dirs += (Join-Path $root 'Git\usr\bin') }
    }
    if ($env:LOCALAPPDATA) { $dirs += (Join-Path $env:LOCALAPPDATA 'Programs\Git\usr\bin') }
    foreach ($d in $dirs) {
        $exe = Join-Path $d 'ssh-keygen.exe'
        if (Test-Path -LiteralPath $exe -PathType Leaf) { $list += $exe }
    }
    $seen = @{}
    $unique = @()
    foreach ($e in $list) {
        $key = $e.ToLowerInvariant()
        if (-not $seen.ContainsKey($key)) { $seen[$key] = $true; $unique += $e }
    }
    return $unique
}

# Whether $Exe verifies $SigFile over $Data for one of the principals of $SignersFile.
function Test-SignedWith([string]$Exe, [string]$SignersFile, [string[]]$Principals, [string]$SigFile, [byte[]]$Data) {
    $outputs = @()
    foreach ($principal in $Principals) {
        $arguments = "-Y verify -f `"$SignersFile`" -I `"$principal`" -n $Namespace -s `"$SigFile`""
        $r = Invoke-WithInput $Exe $arguments $Data
        if ($r.Code -eq 0) { return @{ Ok = $true; Output = $r.Output } }
        $outputs += $r.Output
    }
    return @{ Ok = $false; Output = ($outputs -join "`n") }
}

# Checks that $Data (SHA256SUMS) is signed by $Signers ($SigFile: SHA256SUMS.sig), with the first
# ssh-keygen of $Candidates that verifies for real. Throws, with a clear message, otherwise.
function Assert-ReleaseSignature([string[]]$Candidates, [string]$Signers, [string]$SigFile, [byte[]]$Data, [string]$WorkDir) {
    if (-not $Candidates -or $Candidates.Count -eq 0) {
        Stop-Install ("ssh-keygen (OpenSSH) is needed to verify the download, and none was found. Nothing was installed.`n" +
            "  Install the OpenSSH Client: Settings > System > Optional features > Add a feature > OpenSSH Client`n" +
            "  (or, as administrator: Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0),`n" +
            "  or Git for Windows (https://git-scm.com/download/win), then run this script again.")
    }
    $signersFile = Join-Path $WorkDir 'release-signers'
    # ASCII, LF line ends: what ssh-keygen reads.
    [System.IO.File]::WriteAllText($signersFile, (($Signers -split "`r?`n") -join "`n") + "`n", (New-Object System.Text.UTF8Encoding $false))
    $principals = @()
    foreach ($line in ($Signers -split "`r?`n")) {
        $line = $line.Trim()
        if ($line -and -not $line.StartsWith('#')) { $principals += ($line -split '\s+')[0] }
    }
    $principals = @($principals | Sort-Object -Unique)
    # The same data with one more byte: a real verifier refuses the signature over it.
    $altered = New-Object byte[] ($Data.Length + 1)
    [System.Array]::Copy($Data, $altered, $Data.Length)
    $altered[$Data.Length] = 0x0A
    $refusedBy = @()
    $unusable = @()
    foreach ($exe in $Candidates) {
        $good = Test-SignedWith $exe $signersFile $principals $SigFile $Data
        if (-not $good.Ok) {
            # Too old for -Y verify (OpenSSH before 8.1), or the signature is wrong: try the next
            # one. Nothing is trusted unless one tool verifies below.
            if ($good.Output -match 'unknown option|illegal option|usage:') { $unusable += $exe } else { $refusedBy += $exe }
            continue
        }
        $bad = Test-SignedWith $exe $signersFile $principals $SigFile $altered
        if ($bad.Ok) {
            Stop-Install "verification failed: $exe accepts a signature over altered data, it cannot be trusted. Nothing was installed."
        }
        return $exe
    }
    if ($refusedBy.Count -gt 0) {
        Stop-Install "verification failed: SHA256SUMS is not signed by the release key. Nothing was installed."
    }
    Stop-Install ("the ssh-keygen found cannot verify signatures (OpenSSH 8.1 or later is needed): $($unusable -join ', '). Nothing was installed.`n" +
        "  Update the OpenSSH Client (Settings > System > Optional features), or install Git for Windows (https://git-scm.com/download/win), then run this script again.")
}

# Lowercase SHA-256 of a file.
function Get-Sha256([string]$Path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

# The whole check, in order: signature of SHA256SUMS, then the line for $File, then the file's
# hash. Returns the ssh-keygen that verified.
function Assert-Release([string[]]$Candidates, [string]$Signers, [string]$WorkDir, [string]$File) {
    $sumsPath = Join-Path $WorkDir 'SHA256SUMS'
    $data = [System.IO.File]::ReadAllBytes($sumsPath)
    $exe = Assert-ReleaseSignature $Candidates $Signers (Join-Path $WorkDir 'SHA256SUMS.sig') $data $WorkDir
    $expected = Get-ListedHash ([System.Text.Encoding]::UTF8.GetString($data)) $File
    if ((Get-Sha256 (Join-Path $WorkDir $File)) -cne $expected) {
        Stop-Install "verification failed: $File does not match the signed SHA256SUMS. Nothing was installed."
    }
    return $exe
}

function Get-File([string]$Url, [string]$Path) {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Path -Headers @{ 'User-Agent' = 'steno-installer' }
}

function Install-Steno([string]$Wanted) {
    if ([System.Environment]::OSVersion.Platform -ne [System.PlatformID]::Win32NT) {
        Stop-Install "this script is for Windows; on macOS and Linux use install.sh (README)."
    }
    $arch = $env:PROCESSOR_ARCHITEW6432
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
    if ($arch -ne 'AMD64') {
        Stop-Install "the prebuilt package is for x64 Windows only (this computer: $arch)."
    }
    # PowerShell 5.1 may still default to TLS 1.0, which GitHub refuses.
    [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.ServicePointManager]::SecurityProtocol -bor [System.Net.SecurityProtocolType]::Tls12

    $v = $Wanted
    if (-not $v) {
        $latest = Invoke-RestMethod -UseBasicParsing -Uri "https://api.github.com/repos/$Repo/releases/latest" `
            -Headers @{ 'Accept' = 'application/vnd.github+json'; 'User-Agent' = 'steno-installer' }
        $v = [string]$latest.tag_name
        if (-not $v) { Stop-Install "could not find the latest release of $Repo." }
    }
    if ($v.StartsWith('v')) { $v = $v.Substring(1) }
    if (-not (Test-ReleaseVersion $v)) { Stop-Install "invalid version: $v (expected X.Y.Z)" }

    $file = Get-InstallerName $v
    $url = "https://github.com/$Repo/releases/download/v$v"
    $work = Join-Path ([System.IO.Path]::GetTempPath()) ("steno-install-" + [System.Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Write-Host "Downloading Steno $v..."
        try {
            Get-File "$url/$file" (Join-Path $work $file)
        } catch {
            Stop-Install "download failed: $url/$file (Steno $v may have no Windows package)."
        }
        try {
            Get-File "$url/SHA256SUMS" (Join-Path $work 'SHA256SUMS')
            Get-File "$url/SHA256SUMS.sig" (Join-Path $work 'SHA256SUMS.sig')
        } catch {
            Stop-Install "the signature of v$v is missing from the release: not installing."
        }
        Write-Host "Verifying the release signature..."
        $exe = Assert-Release (Get-SshKeygenCandidates) $ReleaseSigners $work $file
        Write-Host "Verified (with $exe)."

        # Silent, per user. The installer closes a running Steno itself. Started right after the
        # check, from this script's own new folder.
        Write-Host "Installing..."
        $p = Start-Process -FilePath (Join-Path $work $file) -ArgumentList '/S' -Wait -PassThru
        if ($p.ExitCode -ne 0) { Stop-Install "the installer failed (exit code $($p.ExitCode))." }
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Where it went: the installer records it, quoted (per user). By default
    # %LOCALAPPDATA%\Programs\Steno, never the data folder (app/src-tauri/windows/installer-hooks.nsh).
    $dir = $null
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Steno'
    if (Test-Path -LiteralPath $key) { $dir = [string](Get-Item -LiteralPath $key).GetValue('InstallLocation') }
    if ($dir) { $dir = $dir.Trim('"') } else { $dir = Join-Path $env:LOCALAPPDATA 'Programs\Steno' }
    # As install.sh: the speech models now, not at the first meeting. A failure is not fatal.
    $audio = Join-Path $dir 'steno-audio.exe'
    if (Test-Path -LiteralPath $audio -PathType Leaf) {
        & $audio --version *> $null
        if ($LASTEXITCODE -eq 0) {
            Write-Host "Downloading the speech models (first install only, a few minutes)..."
            & $audio --prefetch-models
            if ($LASTEXITCODE -ne 0) { Write-Host "Model download failed: Steno will retry at the first meeting." }
        }
    }
    Write-Host ""
    Write-Host "Steno $v is installed in $dir. Launch it from the Start menu."
}

# Dot-sourced (tests): define the functions only.
if ($MyInvocation.InvocationName -ne '.') {
    try {
        Install-Steno $Version
    } catch {
        Write-Host $_.Exception.Message -ForegroundColor Red
        exit 1
    }
}

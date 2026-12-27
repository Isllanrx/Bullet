param(
    [string]$Version = $env:BULLET_VERSION,
    [switch]$PreRelease = ($env:BULLET_PRERELEASE -eq '1'),
    [switch]$NoLaunch = ($env:BULLET_NO_LAUNCH -eq '1'),
    [switch]$RequireSigned = ($env:BULLET_REQUIRE_SIGNED -eq '1'),
    [string]$ExpectedSigner = $env:BULLET_EXPECTED_SIGNER
)

function Find-OpenSsl {
    $candidates = @(Get-Command openssl -CommandType Application -ErrorAction SilentlyContinue | ForEach-Object { $_.Source })
    $git = Get-Command git -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($git) {
        $gitRoot = Split-Path (Split-Path $git.Source)
        $candidates += Join-Path $gitRoot 'mingw64\bin\openssl.exe'
        $candidates += Join-Path $gitRoot 'usr\bin\openssl.exe'
    }
    foreach ($candidate in $candidates) {
        if (-not (Test-Path -LiteralPath $candidate)) { continue }
        if ((& $candidate version) -match '^OpenSSL ([3-9]|\d{2,})\.') { return $candidate }
    }
}

function Test-ReleaseSignature([string]$OpenSsl, [string]$SumsPath, [string]$SignaturePath) {
    $publicKey = '2093def4a42c101563c0ed8726fbf217f49b6d69ba973128b9bc3a445a63aa94'
    $signature = "$(Get-Content -LiteralPath $SignaturePath -Raw)".Trim()
    if ($signature -notmatch '^[0-9a-fA-F]{128}$') { return $false }
    $toBytes = { param($hex) [byte[]]@(for ($i = 0; $i -lt $hex.Length; $i += 2) { [Convert]::ToByte($hex.Substring($i, 2), 16) }) }
    $keyPath = "$SignaturePath.pub.der"
    $binaryPath = "$SignaturePath.bin"
    [IO.File]::WriteAllBytes($keyPath, (& $toBytes "302a300506032b6570032100$publicKey"))
    [IO.File]::WriteAllBytes($binaryPath, (& $toBytes $signature))
    & $OpenSsl pkeyutl -verify -pubin -inkey $keyPath -keyform DER -rawin -in $SumsPath -sigfile $binaryPath | Out-Null
    return $LASTEXITCODE -eq 0
}

function Install-Bullet {
    param(
        [string]$Version,
        [switch]$PreRelease,
        [switch]$NoLaunch,
        [switch]$RequireSigned,
        [string]$ExpectedSigner
    )

    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $total = [Diagnostics.Stopwatch]::StartNew()
    $logDir = $null
    $logFile = $null
    try {
        $logDir = Join-Path $env:LOCALAPPDATA 'Bullet\logs'
        New-Item -ItemType Directory -Path $logDir -Force | Out-Null
        if (Test-Path -LiteralPath $logDir -PathType Container) {
            $logFile = Join-Path $logDir ('install-{0}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
        }
    } catch {
        $logFile = $null
    }

    function Write-InstallLog([string]$Message) {
        if (-not $logFile) { return }
        try {
            Add-Content -LiteralPath $logFile -Encoding UTF8 -Value ('{0} {1}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fffzzz'), $Message)
        } catch {
            Set-Variable -Name logFile -Value $null -Scope 1
        }
    }

    trap {
        Write-InstallLog "Install failed after $($total.ElapsedMilliseconds) ms: $($_.Exception.Message)"
        break
    }

    $signerState = if ($ExpectedSigner) { 'set' } else { 'unset' }
    Write-InstallLog "Install started: version=$Version prerelease=$PreRelease no_launch=$NoLaunch require_signed=$RequireSigned expected_signer=$signerState powershell=$($PSVersionTable.PSVersion) os=$([Environment]::OSVersion.VersionString) x64=$([Environment]::Is64BitOperatingSystem)"

    $repo = 'Isllanrx/Bullet'
    $api = "https://api.github.com/repos/$repo/releases"
    $headers = @{ 'User-Agent' = 'bullet-install'; 'Accept' = 'application/vnd.github+json' }
    $download = @{ 'User-Agent' = 'bullet-install' }

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'Bullet needs 64-bit Windows 10 or 11.'
    }

    function Invoke-WithRetry([scriptblock]$Action, [string]$What) {
        for ($attempt = 1; ; $attempt++) {
            try { return & $Action }
            catch {
                if ($attempt -ge 3) { throw "Could not $What after $attempt attempts: $($_.Exception.Message)" }
                Start-Sleep -Seconds (2 * $attempt)
            }
        }
    }

    $step = [Diagnostics.Stopwatch]::StartNew()
    $release = Invoke-WithRetry -What 'read the release list from GitHub' -Action {
        if ($Version) {
            $tag = if ($Version.StartsWith('v')) { $Version } else { "v$Version" }
            Invoke-RestMethod -Uri "$api/tags/$tag" -Headers $headers -TimeoutSec 30 -UseBasicParsing
        } elseif ($PreRelease) {
            (Invoke-RestMethod -Uri "$api`?per_page=10" -Headers $headers -TimeoutSec 30 -UseBasicParsing) |
                Where-Object { -not $_.draft } | Select-Object -First 1
        } else {
            Invoke-RestMethod -Uri "$api/latest" -Headers $headers -TimeoutSec 30 -UseBasicParsing
        }
    }
    if (-not $release) { throw 'No published Bullet release was found.' }

    $setup = $release.assets | Where-Object { $_.name -match '^Bullet-Setup-.+-x64\.exe$' } | Select-Object -First 1
    $sums = $release.assets | Where-Object { $_.name -eq 'SHA256SUMS' } | Select-Object -First 1
    $sumsSig = $release.assets | Where-Object { $_.name -eq 'SHA256SUMS.sig' } | Select-Object -First 1
    Write-InstallLog "Release found: tag=$($release.tag_name) prerelease=$($release.prerelease) published=$($release.published_at) elapsed_ms=$($step.ElapsedMilliseconds)"
    Write-InstallLog "Release assets: setup=$($setup.browser_download_url) sums=$($sums.browser_download_url) signature=$(if ($sumsSig) { $sumsSig.browser_download_url } else { 'none' })"
    if (-not $setup -or -not $sums) {
        throw "Release $($release.tag_name) has no installer or SHA256SUMS."
    }
    Write-Host "Bullet $($release.tag_name): downloading $($setup.name)"

    $work = Join-Path ([IO.Path]::GetTempPath()) ("bullet-install-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $setupPath = Join-Path $work $setup.name
        $sumsPath = Join-Path $work 'SHA256SUMS'
        $step.Restart()
        Invoke-WithRetry -What "download $($setup.name)" -Action {
            Invoke-WebRequest -Uri $setup.browser_download_url -OutFile $setupPath -Headers $download -TimeoutSec 600 -UseBasicParsing
        } | Out-Null
        Write-InstallLog "Installer downloaded: file=$($setup.name) bytes=$((Get-Item -LiteralPath $setupPath).Length) elapsed_ms=$($step.ElapsedMilliseconds)"
        $step.Restart()
        Invoke-WithRetry -What 'download SHA256SUMS' -Action {
            Invoke-WebRequest -Uri $sums.browser_download_url -OutFile $sumsPath -Headers $download -TimeoutSec 60 -UseBasicParsing
        } | Out-Null
        Write-InstallLog "SHA256SUMS downloaded: bytes=$((Get-Item -LiteralPath $sumsPath).Length) elapsed_ms=$($step.ElapsedMilliseconds)"

        if ($sumsSig) {
            $sigPath = Join-Path $work $sumsSig.name
            Invoke-WithRetry -What "download $($sumsSig.name)" -Action {
                Invoke-WebRequest -Uri $sumsSig.browser_download_url -OutFile $sigPath -Headers $download -TimeoutSec 60 -UseBasicParsing
            } | Out-Null
            $openSsl = Find-OpenSsl
            if ($openSsl) {
                if (-not (Test-ReleaseSignature $openSsl $sumsPath $sigPath)) {
                    throw "Signature verification failed for SHA256SUMS ($($sumsSig.name)). Nothing was installed."
                }
                Write-Host "SHA256SUMS signature verified ($($sumsSig.name))."
                Write-InstallLog "SHA256SUMS Ed25519 signature: verified with openssl at $openSsl"
            } elseif ($RequireSigned) {
                throw "Release includes $($sumsSig.name) and -RequireSigned is set, but OpenSSL 3 is not available to verify SHA256SUMS."
            } else {
                Write-Warning "Found $($sumsSig.name) but OpenSSL 3 is not installed; skipping the SHA256SUMS signature check."
                Write-InstallLog 'SHA256SUMS Ed25519 signature: skipped, OpenSSL 3 is not installed'
            }
        } else {
            if ($RequireSigned) {
                Write-Warning 'Release publishes no signature for SHA256SUMS; enforcing Authenticode signature on the installer.'
            }
            Write-InstallLog 'SHA256SUMS Ed25519 signature: the release publishes none'
        }

        $expected = Get-Content $sumsPath | ForEach-Object {
            $parts = $_.Trim() -split '\s+\*?', 2
            if ($parts.Count -eq 2 -and $parts[1] -eq $setup.name -and $parts[0] -match '^[0-9a-fA-F]{64}$') {
                $parts[0].ToLowerInvariant()
            }
        } | Select-Object -First 1
        if (-not $expected) { throw "SHA256SUMS does not list a valid SHA-256 entry for $($setup.name)." }
        $actual = (Get-FileHash -Path $setupPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $expected) {
            throw "Checksum mismatch for $($setup.name): expected $expected, got $actual. Nothing was installed."
        }
        Write-Host "Checksum verified: $actual"
        Write-InstallLog "SHA-256 verified: $actual"

        $authSig = Get-AuthenticodeSignature -FilePath $setupPath
        Write-InstallLog "Authenticode: status=$($authSig.Status) signer=$(if ($authSig.SignerCertificate) { $authSig.SignerCertificate.Subject } else { 'none' })"
        if ($authSig.Status -eq 'Valid') {
            $subject = $authSig.SignerCertificate.Subject
            if ($ExpectedSigner -and ($subject -notlike "*$ExpectedSigner*")) {
                throw "Unexpected installer signer '$subject' (expected '$ExpectedSigner'). Nothing was installed."
            }
            Write-Host "Authenticode signature verified: $subject"
        } elseif ($authSig.Status -eq 'NotSigned') {
            if ($RequireSigned -or $ExpectedSigner) {
                throw "Installer $($setup.name) is not Authenticode-signed (Status=NotSigned). Refusing to install."
            }
            Write-Warning 'Bullet is not code-signed; Windows SmartScreen may warn about the installer.'
        } else {
            throw "Installer $($setup.name) failed Authenticode verification (Status=$($authSig.Status): $($authSig.StatusMessage)). Nothing was installed."
        }

        $elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator)
        $setupArgs = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPPLICATIONS'
        $setupLog = 'none'
        if ($logFile) {
            $setupLog = Join-Path $logDir "setup-$($release.tag_name).log"
            $setupArgs += " /LOG=`"$setupLog`""
        }
        Write-Host 'Installing; Windows asks for administrator permission once, for the copy into Program Files.'
        Write-InstallLog "Installer starting: args=$setupArgs elevated=$elevated setup_log=$setupLog"
        $step.Restart()
        $process = if ($elevated) {
            Start-Process -FilePath $setupPath -ArgumentList $setupArgs -Wait -PassThru
        } else {
            Start-Process -FilePath $setupPath -ArgumentList $setupArgs -Verb RunAs -Wait -PassThru
        }
        Write-InstallLog "Installer finished: exit_code=$($process.ExitCode) elapsed_ms=$($step.ElapsedMilliseconds)"
        if ($process.ExitCode -ne 0) {
            throw "The installer exited with code $($process.ExitCode)."
        }
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    $installDir = $null
    try {
        $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
            [Microsoft.Win32.RegistryHive]::LocalMachine,
            [Microsoft.Win32.RegistryView]::Registry64
        )
        $subKey = $baseKey.OpenSubKey('SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{D387A5B1-8C56-4D2A-94B8-975DE11C6B45}_is1')
        if ($subKey) {
            $installDir = $subKey.GetValue('InstallLocation')
            $subKey.Close()
        }
        $baseKey.Close()
    } catch {
        Write-InstallLog "Install location not read from the registry: $($_.Exception.Message)"
    }
    if (-not $installDir) {
        Write-InstallLog 'Install location not in the registry; using the Program Files default'
        $pf = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
        $installDir = Join-Path $pf 'Bullet'
    }
    $exe = Join-Path $installDir 'bullet.exe'
    $launcher = Join-Path $installDir 'tools\bullet_launcher.exe'
    $bridge = Join-Path $installDir 'tools\bullet_bridge.dll'
    if (-not (Test-Path -LiteralPath $exe)) { throw "Bullet was not found at $exe after the install." }
    if (-not (Test-Path -LiteralPath $launcher) -or -not (Test-Path -LiteralPath $bridge)) {
        throw "Bullet bridge tools were not found under $installDir\tools after the install."
    }
    Write-Host "Bullet $($release.tag_name) installed in $installDir"
    Write-InstallLog "Install verified: dir=$installDir exe and tools present"

    if ($NoLaunch) {
        Write-InstallLog "Install finished without launching: elapsed_ms=$($total.ElapsedMilliseconds)"
        return
    }
    Start-Process -FilePath $exe
    Write-Host 'Bullet started in the system tray.'
    Write-InstallLog "Install finished and Bullet launched: elapsed_ms=$($total.ElapsedMilliseconds)"
}

Install-Bullet -Version $Version -PreRelease:$PreRelease -NoLaunch:$NoLaunch -RequireSigned:$RequireSigned -ExpectedSigner $ExpectedSigner

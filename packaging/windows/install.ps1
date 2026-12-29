$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$script:totalSteps = 7
$script:currentStep = 0
$script:progressWidth = 0

function Write-Step {
    param([string]$Message)
    $script:currentStep++
    Write-Host "[$script:currentStep/$script:totalSteps] $Message"
}

function Write-Detail {
    param([string]$Message)
    Write-Host "      $Message"
}

function Format-Size {
    param([long]$Bytes)
    if ($Bytes -ge 1MB) {
        return '{0:0.0} MB' -f ($Bytes / 1MB)
    }
    if ($Bytes -ge 1KB) {
        return '{0:0.0} KB' -f ($Bytes / 1KB)
    }
    return "$Bytes B"
}

function Write-ProgressLine {
    param([string]$Line)
    $padding = ''
    if ($script:progressWidth -gt $Line.Length) {
        $padding = ' ' * ($script:progressWidth - $Line.Length)
    }
    $script:progressWidth = $Line.Length
    [Console]::Write("`r$Line$padding")
}

function Write-DownloadProgress {
    param([long]$Received, [long]$Total, [double]$Seconds)
    if ($Total -gt 0) {
        $width = 28
        $fraction = [Math]::Min(1.0, $Received / [double]$Total)
        $filled = [int][Math]::Floor($width * $fraction)
        $bar = ('#' * $filled) + ('-' * ($width - $filled))
        $percent = [int][Math]::Floor($fraction * 100)
        $line = '      [{0}] {1,3}%  {2} / {3}' -f $bar, $percent, (Format-Size $Received), (Format-Size $Total)
    }
    else {
        $line = '      {0} downloaded' -f (Format-Size $Received)
    }
    if ($Seconds -gt 0) {
        $speed = [long]($Received / $Seconds)
        $line += '  {0}/s' -f (Format-Size $speed)
    }
    Write-ProgressLine $line
}

function Get-RemoteFile {
    param(
        [string]$Uri,
        [string]$Destination,
        [switch]$ShowProgress
    )
    $request = [System.Net.HttpWebRequest]::Create($Uri)
    $request.UserAgent = 'godray-install'
    $response = $request.GetResponse()
    try {
        $total = $response.ContentLength
        $stream = $response.GetResponseStream()
        try {
            $file = [System.IO.File]::Create($Destination)
            try {
                $buffer = New-Object byte[] 81920
                $received = [long]0
                $watch = [System.Diagnostics.Stopwatch]::StartNew()
                $lastUpdate = [long]-1000
                $interactive = $ShowProgress -and -not [Console]::IsOutputRedirected
                while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
                    $file.Write($buffer, 0, $read)
                    $received += $read
                    if ($interactive -and $watch.ElapsedMilliseconds - $lastUpdate -ge 100) {
                        Write-DownloadProgress $received $total $watch.Elapsed.TotalSeconds
                        $lastUpdate = $watch.ElapsedMilliseconds
                    }
                }
                $watch.Stop()
                $seconds = $watch.Elapsed.TotalSeconds
                if ($interactive) {
                    Write-DownloadProgress $received $total $seconds
                    [Console]::WriteLine()
                    $script:progressWidth = 0
                }
                return [pscustomobject]@{ Bytes = $received; Seconds = $seconds }
            }
            finally {
                $file.Dispose()
                if ($script:progressWidth -gt 0) {
                    [Console]::WriteLine()
                    $script:progressWidth = 0
                }
            }
        }
        finally {
            $stream.Dispose()
        }
    }
    finally {
        $response.Close()
    }
}

Write-Step 'detecting platform'
if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'godray requires 64-bit Windows'
}
Write-Detail 'windows-x64'

Write-Step 'resolving latest release'
$response = Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/formetaohy/Godray/releases/latest' -Headers @{ 'User-Agent' = 'godray-install' }
$final = $null
if ($response.BaseResponse.ResponseUri) {
    $final = $response.BaseResponse.ResponseUri.AbsoluteUri
}
elseif ($response.BaseResponse.RequestMessage) {
    $final = $response.BaseResponse.RequestMessage.RequestUri.AbsoluteUri
}
if (-not $final -or $final -notmatch '/tag/([^/]+)$') {
    throw 'cannot resolve latest release'
}
$tag = $Matches[1]
$version = $tag -replace '^v', ''
Write-Detail $tag

$archive = "godray-$version-windows-x64.tar.gz"
$base = "https://github.com/formetaohy/Godray/releases/download/$tag"
$temporary = Join-Path $env:TEMP ('godray-install-' + [Guid]::NewGuid().ToString('N'))

try {
    New-Item -ItemType Directory -Force $temporary | Out-Null
    $archivePath = Join-Path $temporary $archive
    $sumsPath = Join-Path $temporary 'SHA256SUMS'

    Write-Step "downloading $archive"
    $download = Get-RemoteFile -Uri "$base/$archive" -Destination $archivePath -ShowProgress
    Write-Detail ("downloaded {0} in {1:0.0}s" -f (Format-Size $download.Bytes), $download.Seconds)

    Write-Step 'verifying checksum'
    Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sumsPath

    $line = Get-Content $sumsPath | Where-Object { $_ -match ('\s+\*?' + [regex]::Escape($archive) + '\s*$') } | Select-Object -First 1
    if (-not $line) {
        throw "checksum missing for $archive"
    }
    $expected = ($line -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -Path $archivePath).Hash.ToLowerInvariant()
    if ($expected -ne $actual) {
        throw "checksum mismatch for $archive"
    }
    Write-Detail 'sha256 verified'

    Write-Step 'extracting archive'
    $unpack = Join-Path $temporary 'unpack'
    New-Item -ItemType Directory -Force $unpack | Out-Null
    & tar.exe -xzf $archivePath -C $unpack
    if ($LASTEXITCODE -ne 0) {
        throw "cannot extract $archive"
    }

    $installDir = Join-Path $env:LOCALAPPDATA 'Godray'
    Write-Step "installing to $installDir"
    New-Item -ItemType Directory -Force $installDir | Out-Null
    $files = @('godray.exe', 'godray_capture.dll', 'godray_direct3d.dll', 'godray_metal.dll')
    foreach ($file in $files) {
        $source = Join-Path $unpack $file
        if (-not (Test-Path -PathType Leaf $source)) {
            throw "archive is missing $file"
        }
        $old = Join-Path $installDir "$file.old"
        Remove-Item -Force -ErrorAction SilentlyContinue $old
        Copy-Item -Force $source (Join-Path $installDir $file)
    }
    $androidSource = Join-Path $unpack 'android'
    if (-not (Test-Path -PathType Container $androidSource)) {
        throw 'archive is missing android'
    }
    $androidDestination = Join-Path $installDir 'android'
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $androidDestination
    Copy-Item -Recurse -Force $androidSource $androidDestination
    if (Test-Path -PathType Container (Join-Path $unpack 'D3D12')) {
        $d3d12Source = Join-Path $unpack 'D3D12'
        $d3d12Destination = Join-Path $installDir 'D3D12'
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $d3d12Destination
        Copy-Item -Recurse -Force $d3d12Source $d3d12Destination
    }

    Write-Step 'configuring PATH'
    $normalized = $installDir.TrimEnd('\')
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $entries = @()
    if ($userPath) {
        $entries = @($userPath -split ';' | Where-Object { $_ -ne '' })
    }
    $present = $false
    foreach ($entry in $entries) {
        if ($entry.TrimEnd('\') -ieq $normalized) {
            $present = $true
            break
        }
    }
    if (-not $present) {
        $entries += $installDir
        [Environment]::SetEnvironmentVariable('Path', ($entries -join ';'), 'User')
        Write-Detail "added $installDir to user PATH"
    }
    else {
        Write-Detail "user PATH already includes $installDir"
    }
    $processPresent = $false
    foreach ($entry in ($env:Path -split ';')) {
        if ($entry.TrimEnd('\') -ieq $normalized) {
            $processPresent = $true
            break
        }
    }
    if (-not $processPresent) {
        $env:Path = "$installDir;$env:Path"
    }
    Write-Host "installed godray $version to $installDir"
    Write-Host "run 'godray help' to get started"
}
finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $temporary
}

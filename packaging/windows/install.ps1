$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$script:interactive = -not [Console]::IsOutputRedirected
$script:progressWidth = 0

function Write-Row {
    param([string]$Label, [string]$Value)
    Write-Host '  ' -NoNewline
    Write-Host ($Label.PadRight(8)) -ForegroundColor Gray -NoNewline
    Write-Host "  $Value"
}

function Format-Size {
    param([long]$Bytes)
    if ($Bytes -ge 1GB) {
        return '{0:0.0} GB' -f ($Bytes / 1GB)
    }
    if ($Bytes -ge 1MB) {
        return '{0:0.0} MB' -f ($Bytes / 1MB)
    }
    if ($Bytes -ge 1KB) {
        return '{0:0.0} KB' -f ($Bytes / 1KB)
    }
    return "$Bytes B"
}

function Format-Path {
    param([string]$Path)
    $homePath = $env:USERPROFILE
    if ($homePath -and $Path.StartsWith($homePath, [System.StringComparison]::OrdinalIgnoreCase)) {
        return '~' + $Path.Substring($homePath.Length)
    }
    return $Path
}

function Write-DownloadProgress {
    param([long]$Received, [long]$Total)
    $width = 24
    if ($Total -gt 0) {
        $fraction = [Math]::Min(1.0, $Received / [double]$Total)
        $filled = [int][Math]::Floor($width * $fraction)
        $bar = ('#' * $filled) + ('-' * ($width - $filled))
        $percent = [int][Math]::Floor($fraction * 100)
        if ($Received -ge $Total) {
            $size = Format-Size $Total
        }
        else {
            $size = '{0} / {1}' -f (Format-Size $Received), (Format-Size $Total)
        }
        $line = "            [$bar] {0,3}%  $size" -f $percent
    }
    else {
        $line = '            {0} downloaded' -f (Format-Size $Received)
    }
    $padding = ''
    if ($script:progressWidth -gt $line.Length) {
        $padding = ' ' * ($script:progressWidth - $line.Length)
    }
    $script:progressWidth = $line.Length
    [Console]::Write("`r$line$padding")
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
                $active = $ShowProgress -and $script:interactive
                while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
                    $file.Write($buffer, 0, $read)
                    $received += $read
                    if ($active -and $watch.ElapsedMilliseconds - $lastUpdate -ge 100) {
                        Write-DownloadProgress $received $total
                        $lastUpdate = $watch.ElapsedMilliseconds
                    }
                }
                $watch.Stop()
                if ($active) {
                    Write-DownloadProgress $received $total
                    [Console]::WriteLine()
                    $script:progressWidth = 0
                }
                return $received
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

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'godray requires 64-bit Windows'
}
Write-Row 'platform' 'windows-x64'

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
Write-Row 'release' $tag

$archive = "godray-$version-windows-x64.tar.gz"
$base = "https://github.com/formetaohy/Godray/releases/download/$tag"
$temporary = Join-Path $env:TEMP ('godray-install-' + [Guid]::NewGuid().ToString('N'))

try {
    New-Item -ItemType Directory -Force $temporary | Out-Null
    $archivePath = Join-Path $temporary $archive
    $sumsPath = Join-Path $temporary 'SHA256SUMS'

    if ($script:interactive) {
        Write-Row 'download' $archive
        $null = Get-RemoteFile -Uri "$base/$archive" -Destination $archivePath -ShowProgress
    }
    else {
        $bytes = Get-RemoteFile -Uri "$base/$archive" -Destination $archivePath
        Write-Row 'download' ('{0} ({1})' -f $archive, (Format-Size $bytes))
    }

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
    Write-Row 'checksum' 'sha256 verified'

    $unpack = Join-Path $temporary 'unpack'
    New-Item -ItemType Directory -Force $unpack | Out-Null
    & tar.exe -xzf $archivePath -C $unpack
    if ($LASTEXITCODE -ne 0) {
        throw "cannot extract $archive"
    }

    $installDir = Join-Path $env:LOCALAPPDATA 'Godray'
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
    Write-Row 'install' (Format-Path $installDir)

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
        Write-Row 'path' 'added to user PATH'
    }
    else {
        Write-Row 'path' 'already on PATH'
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

    Write-Host ''
    Write-Host ("  godray $version installed; run 'godray help' to get started") -ForegroundColor Green
}
finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $temporary
}

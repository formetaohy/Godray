$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'godray requires 64-bit Windows'
}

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
$archive = "godray-$version-windows-x64.tar.gz"
$base = "https://github.com/formetaohy/Godray/releases/download/$tag"
$temporary = Join-Path $env:TEMP ('godray-install-' + [Guid]::NewGuid().ToString('N'))

try {
    New-Item -ItemType Directory -Force $temporary | Out-Null
    $archivePath = Join-Path $temporary $archive
    $sumsPath = Join-Path $temporary 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$archive" -OutFile $archivePath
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

    $unpack = Join-Path $temporary 'unpack'
    New-Item -ItemType Directory -Force $unpack | Out-Null
    & tar.exe -xzf $archivePath -C $unpack
    if ($LASTEXITCODE -ne 0) {
        throw "cannot extract $archive"
    }

    $files = @('godray.exe', 'godray_capture.dll', 'godray_direct3d.dll', 'godray_metal.dll')
    $installDir = Join-Path $env:LOCALAPPDATA 'Godray'
    New-Item -ItemType Directory -Force $installDir | Out-Null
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
}
finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $temporary
}

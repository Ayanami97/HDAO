param(
    [string]$OutputDir = (Join-Path (Split-Path $PSScriptRoot -Parent) 'core'),
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

function Get-Sha256([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# 1. Mihomo (Clash.Meta) Windows amd64
$mihomoExe = Join-Path $OutputDir 'mihomo.exe'
if ($Force -or -not (Test-Path -LiteralPath $mihomoExe)) {
    Write-Host 'Fetching latest Mihomo Windows amd64 release metadata...'
    $release = Invoke-RestMethod -Uri 'https://api.github.com/repos/MetaCubeX/mihomo/releases/latest' -Headers @{ 'User-Agent' = 'HDAO-Build' }
    $asset = $release.assets | Where-Object { $_.name -match '^mihomo-windows-amd64-v\d.*\.zip$' -and $_.name -notmatch 'compatible|go\d' } | Select-Object -First 1
    if (-not $asset) {
        $asset = $release.assets | Where-Object { $_.name -match '^mihomo-windows-amd64-compatible-v\d.*\.zip$' } | Select-Object -First 1
    }
    if (-not $asset) { throw 'Could not find mihomo windows amd64 zip asset in latest release' }
    $zipPath = Join-Path $env:TEMP ('hdao-' + $asset.name)
    Write-Host "Downloading $($asset.name)..."
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipPath -UseBasicParsing
    $extractDir = Join-Path $env:TEMP ('hdao-mihomo-' + [Guid]::NewGuid().ToString('N'))
    try {
        Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
        $exe = Get-ChildItem -Path $extractDir -Filter '*.exe' -Recurse | Select-Object -First 1
        if (-not $exe) { throw 'No .exe found inside Mihomo archive' }
        Copy-Item -LiteralPath $exe.FullName -Destination $mihomoExe -Force
    } finally {
        Remove-Item -LiteralPath $zipPath -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $extractDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# 2. Wintun amd64 (wintun.dll)
$wintunDll = Join-Path $OutputDir 'wintun.dll'
if ($Force -or -not (Test-Path -LiteralPath $wintunDll)) {
    $zipPath = Join-Path $env:TEMP 'hdao-wintun.zip'
    $extractDir = Join-Path $env:TEMP ('hdao-wintun-' + [Guid]::NewGuid().ToString('N'))
    Write-Host 'Downloading Wintun 0.14.1...'
    Invoke-WebRequest -Uri 'https://www.wintun.net/builds/wintun-0.14.1.zip' -OutFile $zipPath -UseBasicParsing
    try {
        Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
        $dll = Join-Path $extractDir 'wintun\bin\amd64\wintun.dll'
        if (-not (Test-Path -LiteralPath $dll)) { throw 'wintun/bin/amd64/wintun.dll not found in archive' }
        Copy-Item -LiteralPath $dll -Destination $wintunDll -Force
    } finally {
        Remove-Item -LiteralPath $zipPath -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $extractDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# 3. GeoIP country.mmdb (MetaCubeX meta-rules-dat)
$mmdbPath = Join-Path $OutputDir 'country.mmdb'
if ($Force -or -not (Test-Path -LiteralPath $mmdbPath)) {
    Write-Host 'Downloading country.mmdb...'
    Invoke-WebRequest -Uri 'https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/country.mmdb' -OutFile $mmdbPath -UseBasicParsing
}

foreach ($f in @($mihomoExe, $wintunDll, $mmdbPath)) {
    if (-not (Test-Path -LiteralPath $f) -or (Get-Item -LiteralPath $f).Length -lt 1024) {
        throw "Asset verification failed: $f"
    }
    Write-Host ("OK  {0}  ({1:N0} bytes)  sha256={2}" -f (Split-Path $f -Leaf), (Get-Item -LiteralPath $f).Length, (Get-Sha256 $f))
}

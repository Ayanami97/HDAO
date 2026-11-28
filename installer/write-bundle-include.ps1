param([Parameter(Mandatory=$true)][string]$OutputPath)
$ErrorActionPreference = 'Stop'
$project = Split-Path $PSScriptRoot -Parent
$files = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'bundle-files.txt') -Encoding UTF8
$directories = @()
$install = @('!macro InstallBundle')
$uninstall = @('!macro UninstallBundle')
$size = 0L
foreach ($file in $files) {
    $directory = Split-Path $file -Parent
    if ($directory) { $directories += $directory }
    $size += (Get-Item -LiteralPath (Join-Path $project $file)).Length
    $install += if ($directory) { 'SetOutPath "$INSTDIR\' + $directory + '"' } else { 'SetOutPath "$INSTDIR"' }
    $install += 'File "${PROJECT_DIR}\' + $file + '"'
    $uninstall += 'Delete "$INSTDIR\' + $file + '"'
}
# 逐层尝试移除空文件夹，保留用户额外放入的文件。
foreach ($directory in ($directories | Sort-Object -Unique | Sort-Object Length -Descending)) {
    $uninstall += 'RMDir "$INSTDIR\' + $directory + '"'
}
$include = @('!define BUNDLE_SIZE_KB ' + [Math]::Ceiling($size / 1KB)) + $install + @('SetOutPath "$INSTDIR"', '!macroend') + $uninstall + '!macroend'
[IO.File]::WriteAllLines($OutputPath, [string[]]$include, [Text.UTF8Encoding]::new($true))

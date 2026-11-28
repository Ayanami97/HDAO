﻿$ErrorActionPreference='Stop'
$installDir=[System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Programs\Daozai'))
if([System.IO.Path]::GetFullPath($PSScriptRoot) -ne $installDir){throw '卸载脚本只能在岛仔安装目录中运行。'}
$exePath=Join-Path $installDir 'daozai.exe'
Get-Process daozai -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exePath} | ForEach-Object {
    $null=$_.CloseMainWindow();if(-not $_.WaitForExit(3000)){Stop-Process -Id $_.Id}
}
$shell=New-Object -ComObject WScript.Shell
$links=@((Join-Path $shell.SpecialFolders.Item('Desktop') '岛仔.lnk'),(Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔.lnk'),(Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔设置.lnk'),(Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\收集岛仔诊断.lnk'))
foreach($path in $links){if((Test-Path -LiteralPath $path) -and $shell.CreateShortcut($path).TargetPath -eq $exePath){Remove-Item -LiteralPath $path}}
$guide = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔音频插件说明.lnk'
if ((Test-Path -LiteralPath $guide) -and $shell.CreateShortcut($guide).TargetPath -eq (Join-Path $installDir 'plugins\音频插件使用说明.txt')) { Remove-Item -LiteralPath $guide }
$runKey='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
Remove-ItemProperty -Path $runKey -Name Daozai -ErrorAction SilentlyContinue
Remove-Item -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Daozai' -ErrorAction SilentlyContinue
$bundled = @(<# BUNDLE_FILES #>)
$owned = $bundled + @('daozai.exe','daozai-previous.exe','daozai-v0.2-backup.exe','uninstall.ps1','收集岛仔诊断.cmd','scripts\collect-diagnostics.ps1')
foreach($name in $owned){
    $path=Join-Path $installDir $name;if(Test-Path -LiteralPath $path){Remove-Item -LiteralPath $path}
}
$directories = $owned | ForEach-Object { Split-Path $_ -Parent } | Where-Object { $_ } | Sort-Object -Unique | Sort-Object Length -Descending
foreach ($directory in $directories) {
    $path = Join-Path $installDir $directory
    if ((Test-Path -LiteralPath $path -PathType Container) -and -not (Get-ChildItem -LiteralPath $path -Force)) { Remove-Item -LiteralPath $path }
}
if(-not(Get-ChildItem -LiteralPath $installDir -Force)){Remove-Item -LiteralPath $installDir}
Write-Output '岛仔已卸载。待办、饮水记录和设置仍保存在本机用户数据目录中。'

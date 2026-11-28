param([string]$SourceExecutable)
if(-not $SourceExecutable){
    $packaged=Join-Path $PSScriptRoot '..\daozai.exe'
    $SourceExecutable=if(Test-Path -LiteralPath $packaged){$packaged}else{Join-Path $PSScriptRoot '..\target\release\daozai.exe'}
}
$ErrorActionPreference='Stop'
$sourcePath=[System.IO.Path]::GetFullPath($SourceExecutable)
if(-not(Test-Path -LiteralPath $sourcePath)){throw '找不到岛仔程序，请先完成构建。'}
$installDir=Join-Path $env:LOCALAPPDATA 'Programs\Daozai'
$exePath=Join-Path $installDir 'daozai.exe'
New-Item -ItemType Directory -Path $installDir -Force | Out-Null
Get-Process daozai -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exePath} | ForEach-Object {
    $null=$_.CloseMainWindow()
    if(-not $_.WaitForExit(3000)){Stop-Process -Id $_.Id; $_.WaitForExit()}
}
if(Test-Path -LiteralPath $exePath){Copy-Item -LiteralPath $exePath -Destination (Join-Path $installDir 'daozai-previous.exe') -Force}
Copy-Item -LiteralPath $sourcePath -Destination $exePath -Force
$project = Split-Path $PSScriptRoot -Parent
$bundled = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'bundle-files.txt') -Encoding UTF8
foreach ($name in $bundled) {
    $destination = Join-Path $installDir $name
    New-Item -ItemType Directory -Path (Split-Path $destination -Parent) -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $project $name) -Destination $destination -Force
}
# 卸载器内嵌编译时同一份文件清单；卸载时不从用户可编辑的独立清单取路径。
$uninstaller = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'uninstall.ps1'))
$quotedFiles = $bundled | ForEach-Object { "'" + $_.Replace("'", "''") + "'" }
$uninstaller = $uninstaller.Replace('<# BUNDLE_FILES #>', ($quotedFiles -join ', '))
[IO.File]::WriteAllText((Join-Path $installDir 'uninstall.ps1'), $uninstaller, [Text.UTF8Encoding]::new($true))
$shell=New-Object -ComObject WScript.Shell
$entries=@(
    @((Join-Path $shell.SpecialFolders.Item('Desktop') '岛仔.lnk'),''),
    @((Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔.lnk'),''),
    @((Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔设置.lnk'),'--settings')
)
foreach($entry in $entries){
    $link=$shell.CreateShortcut($entry[0]);$link.TargetPath=$exePath;$link.Arguments=$entry[1]
    $link.WorkingDirectory=$installDir;$link.IconLocation=$exePath+',0';$link.Description='岛仔 Daozai';$link.Save()
}
$guide = $shell.CreateShortcut((Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\岛仔音频插件说明.lnk'))
$guide.TargetPath = Join-Path $installDir 'plugins\音频插件使用说明.txt'
$guide.Save()
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Daozai'
New-Item -Path $key -Force | Out-Null
$version=(Get-Item -LiteralPath $exePath).VersionInfo.FileVersion
$psExe=Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
$values=@{DisplayName='岛仔 Daozai';DisplayVersion=$version;Publisher='岛仔';InstallLocation=$installDir;DisplayIcon=$exePath+',0';UninstallString=('"'+$psExe+'" -NoProfile -ExecutionPolicy Bypass -File "'+(Join-Path $installDir 'uninstall.ps1')+'"')}
foreach($name in $values.Keys){New-ItemProperty -Path $key -Name $name -Value $values[$name] -PropertyType String -Force | Out-Null}
foreach($name in @('NoModify','NoRepair')){New-ItemProperty -Path $key -Name $name -Value 1 -PropertyType DWord -Force | Out-Null}
Start-Process -FilePath $exePath -WorkingDirectory $installDir -WindowStyle Hidden
Write-Output ('岛仔 '+$version+' 已安装：'+$exePath)

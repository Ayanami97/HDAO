param(
    [string]$ToolchainRoot = (Join-Path (Split-Path $PSScriptRoot -Parent) '..\toolchain'),
    [switch]$Test,
    [string]$OutputDirectory = (Join-Path (Split-Path $PSScriptRoot -Parent) '..\Daozai-MiHome')
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
if (Test-Path -LiteralPath (Join-Path $ToolchainRoot 'cargo\bin\cargo.exe')) {
    $env:CARGO_HOME = [IO.Path]::GetFullPath((Join-Path $ToolchainRoot 'cargo'))
    $env:RUSTUP_HOME = [IO.Path]::GetFullPath((Join-Path $ToolchainRoot 'rustup'))
    $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
}
if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
    throw 'Rust 未安装。请先安装官方 Rust stable x64 MSVC 工具链，或用 -ToolchainRoot 指定本地工具链目录。'
}
$env:DAOZAI_TEST_BUILD = '1'
$env:DAOZAI_BUILD_LABEL = '0.6.72 + MiHome / Peripherals / Audio'
$cargoArguments = @('--locked', '--target', 'x86_64-pc-windows-msvc')
Push-Location $projectRoot
try {
    if ($Test) {
        & cargo test @cargoArguments --all-targets --features record,sdk-js,sdk-material -- --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw '测试失败，停止打包。' }
    }
    & cargo build @cargoArguments --release --features sdk-js,sdk-material --bin daozai
    if ($LASTEXITCODE -ne 0) { throw '编译失败。' }
    $targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $projectRoot 'target' }
    $binary = Join-Path $targetRoot 'x86_64-pc-windows-msvc\release\daozai.exe'
    & (Join-Path $PSScriptRoot 'check-runtime.ps1') -Executable $binary
    New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
    Copy-Item -LiteralPath $binary -Destination (Join-Path $OutputDirectory 'daozai.exe')
    foreach ($name in @('LICENSE','LICENSE-MIT','LICENSE-MIHOME','LICENSE-WISLAND','THIRD_PARTY_NOTICES.txt','THIRD_PARTY_PERIPHERALS.txt')) {
        $path = Join-Path $projectRoot $name
        if (Test-Path -LiteralPath $path) { Copy-Item -LiteralPath $path -Destination $OutputDirectory }
    }
    Copy-Item -Path (Join-Path $projectRoot 'local-package\*') -Destination $OutputDirectory -Recurse -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'docs\MIHOME-SOURCES.md') -Destination $OutputDirectory
    Copy-Item -LiteralPath (Join-Path $projectRoot 'docs\WISLAND-STYLE.md') -Destination $OutputDirectory
    Get-FileHash -LiteralPath (Join-Path $OutputDirectory 'daozai.exe') -Algorithm SHA256
} finally { Pop-Location }

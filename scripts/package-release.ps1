<#
.SYNOPSIS
  将 dist/ 与已编译的 TypeInputSetup.exe 打包为 release_assets 下的三个发布包。

.DESCRIPTION
  前置：已运行 `pwsh -File .\build.ps1 -Release`，并已编译
  `cargo build --release -p wind_installer`（产物 wind_input/target/release/TypeInputSetup.exe）。
  产物：
    release_assets/<name>-Installer/        安装器目录（TypeInputSetup.exe + payload/ + 使用与MCP说明.md）
    release_assets/<name>-Installer.zip
    release_assets/<name>-Portable.zip      含模型与运行库的完整便携版
    release_assets/<name>-Lite-NoModel.zip  不含 models/ 的轻量便携版
    release_assets/SHA256SUMS.txt
  以及仓库根目录的 TypeInput-Transformer便携版.zip / TypeInput-精简便携版.zip 副本。
#>
[CmdletBinding()]
param([switch]$SkipRootCopies)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Get-Content -LiteralPath (Join-Path $root 'docs\VERSION') -Raw).Trim()
$dist = Join-Path $root 'dist'
$setup = Join-Path $root 'wind_input\target\release\TypeInputSetup.exe'
$rel = Join-Path $root 'release_assets'
$base = "TypeInput-v$version-Windows-x64"
$installerDir = Join-Path $rel "$base-Installer"
$zipInstaller = Join-Path $rel "$base-Installer.zip"
$zipPortable = Join-Path $rel "$base-Portable.zip"
$zipLite = Join-Path $rel "$base-Lite-NoModel.zip"
$stageRoot = Join-Path $rel "_stage"

function Copy-ReleaseCommon {
    param([string]$Src, [string]$Dst)
    New-Item -ItemType Directory -Force -Path $Dst | Out-Null
    foreach ($f in 'wind_input.exe', 'wind_panel.exe', 'wind_rerank_worker.exe', 'wind_tsf.dll', '使用与MCP说明.md', 'fetch-model.ps1') {
        $p = Join-Path $Src $f
        if (-not (Test-Path -LiteralPath $p)) { throw "dist 缺少 $f，请先运行 build.ps1 -Release" }
        Copy-Item -LiteralPath $p -Destination (Join-Path $Dst $f) -Force
    }
    foreach ($d in 'data', 'runtime', 'models', 'licenses') {
        $p = Join-Path $Src $d
        if (-not (Test-Path -LiteralPath $p)) { throw "dist 缺少 $d/，请先运行 build.ps1 -Release" }
        Copy-Item -LiteralPath $p -Destination (Join-Path $Dst $d) -Recurse -Force
    }
}

function New-ZipFromDir {
    param([string]$SrcDir, [string]$ZipPath)
    if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $SrcDir, $ZipPath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $false)
}

if (-not (Test-Path -LiteralPath $setup)) { throw "缺少 $setup，请先编译 wind_installer（release）" }
if (-not (Test-Path -LiteralPath (Join-Path $dist 'models\qwen2.5-0.5b-instruct-q4_k_m.gguf'))) { throw 'dist/models 缺少 GGUF 模型' }
if (-not (Test-Path -LiteralPath (Join-Path $dist 'runtime\llama\llama.dll'))) { throw 'dist/runtime/llama 缺少运行库' }

# 1) 安装器目录：TypeInputSetup.exe + payload/ + 使用与MCP说明.md
if (Test-Path -LiteralPath $installerDir) { Remove-Item -LiteralPath $installerDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $installerDir | Out-Null
Copy-Item -LiteralPath $setup -Destination (Join-Path $installerDir 'TypeInputSetup.exe') -Force
Copy-Item -LiteralPath (Join-Path $dist '使用与MCP说明.md') -Destination (Join-Path $installerDir '使用与MCP说明.md') -Force
Copy-ReleaseCommon -Src $dist -Dst (Join-Path $installerDir 'payload')

# 2) 便携版（含模型）
if (Test-Path -LiteralPath $stageRoot) { Remove-Item -LiteralPath $stageRoot -Recurse -Force }
$stagePortable = Join-Path $stageRoot 'portable'
Copy-ReleaseCommon -Src $dist -Dst $stagePortable
foreach ($f in 'portable_mode', 'register_ime.ps1', 'unregister_ime.ps1', '注册并启动输入法.bat', '卸载并停止输入法.bat') {
    $p = Join-Path $dist $f
    if (-not (Test-Path -LiteralPath $p)) { throw "dist 缺少 $f" }
    Copy-Item -LiteralPath $p -Destination (Join-Path $stagePortable $f) -Force
}

# 3) 轻量便携版（不含 models/，保留 runtime/）
$stageLite = Join-Path $stageRoot 'lite'
Copy-ReleaseCommon -Src $dist -Dst $stageLite
foreach ($f in 'portable_mode', 'register_ime.ps1', 'unregister_ime.ps1', '注册并启动输入法.bat', '卸载并停止输入法.bat') {
    Copy-Item -LiteralPath (Join-Path $dist $f) -Destination (Join-Path $stageLite $f) -Force
}
Remove-Item -LiteralPath (Join-Path $stageLite 'models') -Recurse -Force

Write-Host '压缩安装器包...'
New-ZipFromDir -SrcDir $installerDir -ZipPath $zipInstaller
Write-Host '压缩完整便携包...'
New-ZipFromDir -SrcDir $stagePortable -ZipPath $zipPortable
Write-Host '压缩轻量便携包...'
New-ZipFromDir -SrcDir $stageLite -ZipPath $zipLite

Remove-Item -LiteralPath $stageRoot -Recurse -Force

# 4) SHA256SUMS.txt
$sums = foreach ($z in $zipInstaller, $zipPortable, $zipLite) {
    $h = (Get-FileHash -LiteralPath $z -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $(Split-Path -Leaf $z)"
}
$sums | Set-Content -LiteralPath (Join-Path $rel 'SHA256SUMS.txt') -Encoding ASCII

# 更新检查清单：latest.json 随 GitHub Release 发布，check-update.ps1 读取。
$assetList = foreach ($z in $zipInstaller, $zipPortable, $zipLite) {
    $fi = Get-Item -LiteralPath $z
    [ordered]@{
        name = $fi.Name
        size = $fi.Length
        sha256 = (Get-FileHash -LiteralPath $z -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}
$latest = [ordered]@{
    version = $version
    tag = "v$version"
    assets = @($assetList)
} | ConvertTo-Json -Depth 5
$latest | Set-Content -LiteralPath (Join-Path $rel 'latest.json') -Encoding UTF8

# 5) 根目录中文命名副本
if (-not $SkipRootCopies) {
    Copy-Item -LiteralPath $zipPortable -Destination (Join-Path $root 'TypeInput-Transformer便携版.zip') -Force
    Copy-Item -LiteralPath $zipLite -Destination (Join-Path $root 'TypeInput-精简便携版.zip') -Force
    foreach ($old in '清风输入法-Transformer便携版.zip', '清风输入法-精简便携版.zip') {
        $op = Join-Path $root $old
        if (Test-Path -LiteralPath $op) { Remove-Item -LiteralPath $op -Force }
    }
}

Get-ChildItem -LiteralPath $rel -File | Select-Object Name, Length, LastWriteTime | Format-Table -AutoSize

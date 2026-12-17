<#
.SYNOPSIS
  检查 TypeInput GitHub Release 是否有新版本，可按清单下载并校验发布包（不自动安装）。

.DESCRIPTION
  发布流水线会随 Release 上传 latest.json（版本、各包大小与 SHA-256）。
  本脚本读取最新 Release 的 latest.json，与本机版本比较；-Download 只下载并校验指定包，
  不会替换正在运行的文件。
#>
[CmdletBinding()]
param(
    [string]$Repo = 'gura8390/TypeInput',
    [string]$CurrentVersion,
    [string]$DownloadAsset,
    [string]$OutDir = (Join-Path $env:USERPROFILE 'Downloads'),
    [int]$McpPort = 17325
)

$ErrorActionPreference = 'Stop'
$headers = @{ 'User-Agent' = 'TypeInput-UpdateCheck' }
if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $($env:GITHUB_TOKEN)" }

if (-not $CurrentVersion) {
    try {
        $CurrentVersion = (Invoke-RestMethod -Uri "http://127.0.0.1:$McpPort/health" -TimeoutSec 3).version
    } catch {
        $versionFile = Join-Path (Split-Path $PSScriptRoot -Parent) 'docs\VERSION'
        if (Test-Path -LiteralPath $versionFile) {
            $CurrentVersion = (Get-Content -LiteralPath $versionFile -Raw).Trim()
        }
    }
}
if (-not $CurrentVersion) { throw '无法确定本机版本；请用 -CurrentVersion 指定。' }

$releases = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases?per_page=10" -Headers $headers -TimeoutSec 30
$release = $releases | Where-Object { -not $_.draft } | Select-Object -First 1
if (-not $release) { throw "仓库 $Repo 尚无可用 Release。" }
$manifestAsset = $release.assets | Where-Object { $_.name -eq 'latest.json' } | Select-Object -First 1
if (-not $manifestAsset) { throw "最新 Release $($release.tag_name) 缺少 latest.json。" }
$manifest = Invoke-RestMethod -Uri $manifestAsset.browser_download_url -Headers $headers -TimeoutSec 30

Write-Host "当前版本：$CurrentVersion"
Write-Host "最新版本：$($manifest.version)（$($release.tag_name)）"
if ($manifest.version -eq $CurrentVersion) {
    Write-Host '已是最新版本。'
} else {
    Write-Host '发现新版本。发布包：'
    $manifest.assets | ForEach-Object {
        Write-Host ("  {0}  ({1:N0} 字节)  sha256={2}" -f $_.name, [double]$_.size, $_.sha256)
    }
    Write-Host "发布页：$($release.html_url)"
}

if ($DownloadAsset) {
    $entry = $manifest.assets | Where-Object { $_.name -eq $DownloadAsset } | Select-Object -First 1
    if (-not $entry) { throw "发布清单中没有 $DownloadAsset" }
    $asset = $release.assets | Where-Object { $_.name -eq $DownloadAsset } | Select-Object -First 1
    if (-not $asset) { throw "Release 附件中没有 $DownloadAsset" }
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $target = Join-Path $OutDir $DownloadAsset
    Write-Host "下载 $($asset.browser_download_url) -> $target"
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $target -UseBasicParsing -TimeoutSec 3600 -Headers $headers
    $actual = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $entry.sha256) {
        Remove-Item -LiteralPath $target -Force
        throw "SHA-256 校验失败：期望 $($entry.sha256)，实际 $actual"
    }
    Write-Host "已下载并通过 SHA-256 校验：$target（请手动退出输入法后替换，或运行新的安装器）"
}

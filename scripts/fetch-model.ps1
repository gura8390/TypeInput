<#
.SYNOPSIS
  按需下载 TypeInput 外置整句重排模型（Qwen2.5-0.5B-Instruct Q4_K_M GGUF）并校验 SHA-256。

.DESCRIPTION
  轻量版（Lite-NoModel）不含模型，但保留 CPU 运行库 runtime/llama。运行本脚本后，
  把模型放到应用目录的 models/ 子目录（或仓库根目录 models/，供 build.ps1 组装 dist）。
  文件来源：https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF（Apache-2.0）。
  默认从 HuggingFace 下载；-Mirror 使用 hf-mirror.com。

.PARAMETER Destination
  模型输出目录。默认是仓库根目录下 models/。标准安装版通常是
  "C:\Program Files\TypeInput\models"（写入需要管理员权限）；便携版是 "<解压目录>\models"。

.PARAMETER Mirror
  使用 hf-mirror.com 镜像。

.PARAMETER Force
  目标文件已存在但哈希不匹配时重新下载（匹配则直接复用）。

.EXAMPLE
  pwsh -File .\scripts\fetch-model.ps1
  pwsh -File .\scripts\fetch-model.ps1 -Destination .\dist\models
  pwsh -File .\scripts\fetch-model.ps1 -Destination 'C:\Program Files\TypeInput\models' -Mirror
#>
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path (Split-Path $PSScriptRoot -Parent) 'models'),
    [switch]$Mirror,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$ModelName = 'qwen2.5-0.5b-instruct-q4_k_m.gguf'
$ExpectedSha256 = '74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db'
$ExpectedBytes = 491400032
$HostBase = if ($Mirror) { 'https://hf-mirror.com' } else { 'https://huggingface.co' }
$Url = "$HostBase/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/$ModelName"

New-Item -ItemType Directory -Force -Path $Destination | Out-Null
$Target = Join-Path $Destination $ModelName

function Get-Sha256([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

if (Test-Path -LiteralPath $Target) {
    if ((Get-Sha256 $Target) -eq $ExpectedSha256) {
        Write-Host "模型已存在且 SHA-256 校验通过：$Target"
        exit 0
    }
    if (-not $Force) {
        throw "模型已存在但 SHA-256 不匹配：$Target（使用 -Force 重新下载）"
    }
    Remove-Item -LiteralPath $Target -Force
}

$Temp = "$Target.part"
if (Test-Path -LiteralPath $Temp) { Remove-Item -LiteralPath $Temp -Force }
Write-Host "下载模型（约 491 MB）：$Url"
Write-Host "目标：$Target"
$ProgressPreference = 'SilentlyContinue'
Invoke-WebRequest -Uri $Url -OutFile $Temp -UseBasicParsing -TimeoutSec 3600

if ((Get-Sha256 $Temp) -ne $ExpectedSha256) {
    $actual = Get-Sha256 $Temp
    Remove-Item -LiteralPath $Temp -Force
    throw "模型 SHA-256 校验失败：期望 $ExpectedSha256，实际 $actual"
}
if ((Get-Item -LiteralPath $Temp).Length -ne $ExpectedBytes) {
    $actual = (Get-Item -LiteralPath $Temp).Length
    Remove-Item -LiteralPath $Temp -Force
    throw "模型大小校验失败：期望 $ExpectedBytes 字节，实际 $actual"
}
Move-Item -LiteralPath $Temp -Destination $Target -Force
Write-Host "模型已就绪并校验通过：$Target"
Write-Host '完成。若输入法服务正在运行，重新加载服务或重启输入法后即可启用整句重排。'

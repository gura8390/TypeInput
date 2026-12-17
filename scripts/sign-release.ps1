<#
.SYNOPSIS
  为 TypeInput 发布产物做 Authenticode 代码签名并验证（需要代码签名证书）。

.DESCRIPTION
  环境没有代码签名证书时脚本会直接报错；仓库当前发布的未签名包不会自动获得签名。
  支持两种证书入口：
    1. 当前用户/机器证书存储中的证书：-CertThumbprint <sha1>；
    2. PFX 文件：-PfxPath <path>（密码通过环境变量 SIGN_CERT_PASSWORD 传入）。
  示例：
    pwsh -File scripts\sign-release.ps1 -Paths dist\wind_input.exe,dist\wind_tsf.dll -CertThumbprint ABC...
    pwsh -File scripts\sign-release.ps1 -Paths wind_input\target\release\TypeInputSetup.exe -PfxPath cert.pfx

.PARAMETER Paths
  要签名的 exe/dll 路径列表。

.PARAMETER CertThumbprint
  证书存储中的代码签名证书 SHA-1 指纹。

.PARAMETER PfxPath
  PFX 证书文件路径；密码由环境变量 SIGN_CERT_PASSWORD 提供。

.PARAMETER TimestampUrl
  RFC3161 时间戳服务；传空字符串可跳过（不建议）。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string[]]$Paths,
    [string]$CertThumbprint,
    [string]$PfxPath,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'
$SignToolCandidates = @()
$cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
if ($cmd) { $SignToolCandidates += $cmd.Source }
$kitsBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
if (Test-Path -LiteralPath $kitsBin) {
    $SignToolCandidates += Get-ChildItem -LiteralPath $kitsBin -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' }
}
$SignTool = $SignToolCandidates | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (-not $SignTool) { throw '未找到 signtool.exe（安装 Windows SDK）。' }
if (-not $PfxPath -and -not $CertThumbprint) {
    throw '未提供代码签名证书：请传 -CertThumbprint 或 -PfxPath（并在 SIGN_CERT_PASSWORD 中提供密码）。'
}
$pfxFull = if ($PfxPath) {
    if (-not (Test-Path -LiteralPath $PfxPath)) { throw "PFX 文件不存在：$PfxPath" }
    (Resolve-Path -LiteralPath $PfxPath).Path
} else { $null }

foreach ($p in $Paths) {
    $file = Resolve-Path -LiteralPath $p -ErrorAction Stop
    $args = @('sign', '/fd', 'SHA256', '/v')
    if ($TimestampUrl) { $args += @('/tr', $TimestampUrl, '/td', 'SHA256') }
    if ($pfxFull) {
        $args += @('/f', $pfxFull)
        if ($env:SIGN_CERT_PASSWORD) { $args += @('/p', $env:SIGN_CERT_PASSWORD) }
    } else {
        $args += @('/sha1', $CertThumbprint)
    }
    $args += $file.Path
    & $SignTool @args
    if ($LASTEXITCODE -ne 0) { throw "签名失败：$($file.Path) ($LASTEXITCODE)" }
    & $SignTool verify /pa /v $file.Path
    if ($LASTEXITCODE -ne 0) { throw "签名验证失败：$($file.Path) ($LASTEXITCODE)" }
    Write-Host "已签名并验证：$($file.Path)"
}

<#
.SYNOPSIS
  验证本机标准安装后的 TypeInput 状态，作为升级回归脚本。

.DESCRIPTION
  检查安装文件哈希/版本、注册表卸载项、TSF 注册信息、输入法列表优先级与默认覆盖、
  启动/开始菜单快捷方式、旧版残留清理，以及运行中服务的 MCP 健康与状态。
  安装或升级后运行；只读，不需要管理员权限。写入旧版残留的测试由安装器清理逻辑负责。
#>
[CmdletBinding()]
param(
    [string]$InstallDir = 'C:\Program Files\TypeInput',
    [string]$DistDir = (Join-Path (Split-Path $PSScriptRoot -Parent) 'dist'),
    [int]$McpPort = 17325
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path $PSScriptRoot -Parent
$ExpectedVersion = (Get-Content -LiteralPath (Join-Path $Root 'docs\VERSION') -Raw).Trim()
$Failures = New-Object System.Collections.Generic.List[string]
function Check([string]$Name, [bool]$Condition, [string]$Detail = '') {
    if ($Condition) {
        Write-Host "  [通过] $Name"
    } else {
        Write-Host "  [失败] $Name $Detail"
        $Failures.Add("$Name $Detail")
    }
}

Write-Host '=== 安装文件 ==='
foreach ($f in 'wind_input.exe', 'wind_panel.exe', 'wind_tsf.dll') {
    $path = Join-Path $InstallDir $f
    Check "存在 $f" (Test-Path -LiteralPath $path)
    if (Test-Path -LiteralPath $path) {
        $ver = (Get-Item -LiteralPath $path).VersionInfo
        Check "$f 产品名为 TypeInput" ($ver.ProductName -match 'TypeInput') "实际: $($ver.ProductName)"
        $distPath = Join-Path $DistDir $f
        if (Test-Path -LiteralPath $distPath) {
            $a = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            $b = (Get-FileHash -LiteralPath $distPath -Algorithm SHA256).Hash
            Check "$f 与 dist 哈希一致" ($a -eq $b)
        }
    }
}
$mainVer = (Get-Item -LiteralPath (Join-Path $InstallDir 'wind_input.exe')).VersionInfo.ProductVersion
Check "主服务版本为 $ExpectedVersion" ($mainVer -eq $ExpectedVersion) "实际: $mainVer"
Check '安装目录包含 fetch-model.ps1' (Test-Path -LiteralPath (Join-Path $InstallDir 'fetch-model.ps1'))
foreach ($f in 'wind_rerank_worker.exe', 'fetch-model.ps1', '使用与MCP说明.md') {
    $path = Join-Path $InstallDir $f
    $distPath = Join-Path $DistDir $f
    if ((Test-Path -LiteralPath $path) -and (Test-Path -LiteralPath $distPath)) {
        $a = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
        $b = (Get-FileHash -LiteralPath $distPath -Algorithm SHA256).Hash
        Check "$f 与 dist 哈希一致" ($a -eq $b)
    }
}
Check '安装目录包含 licenses/' (Test-Path -LiteralPath (Join-Path $InstallDir 'licenses\README.md'))
foreach ($d in '.fingerprint', 'deps', 'build', 'incremental', 'examples') {
    Check "安装目录不含 Cargo 产物 $d/" (-not (Test-Path -LiteralPath (Join-Path $InstallDir $d)))
}

Write-Host '=== 旧版残留 ==='
Check '无 n-gram 模型文件 assoc_bigram.txt' (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'data\assoc\assoc_bigram.txt')))
Check '无 n-gram 模型文件 wanxiang-mini.gram' (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'data\schemas\pinyin\grammar\wanxiang-mini.gram')))
Check '无 data/assoc 目录' (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'data\assoc')))
Check '无 data/schemas/pinyin/grammar 目录' (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'data\schemas\pinyin\grammar')))
$oldBackups = @(Get-ChildItem -LiteralPath $InstallDir -Filter '*.old_*' -File -ErrorAction SilentlyContinue)
Check '安装目录无 .old_* 备份' ($oldBackups.Count -eq 0) ($oldBackups.Name -join ', ')

Write-Host '=== 注册表与 TSF ==='
$uninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\TypeInput'
$un = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
Check '卸载项显示名为 TypeInput' ($un.DisplayName -eq 'TypeInput') "实际: $($un.DisplayName)"
Check '卸载项版本匹配' ($un.DisplayVersion -eq $ExpectedVersion) "实际: $($un.DisplayVersion)"
Check '卸载项安装目录匹配' ($un.InstallLocation -eq $InstallDir) "实际: $($un.InstallLocation)"
$clsid = '{99C2EE30-5C57-45A2-9C63-FB54B34FD90A}'
$prof = '{99C2EE31-5C57-45A2-9C63-FB54B34FD90A}'
$profKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid\LanguageProfile\0x00000804\$prof"
$desc = (Get-ItemProperty -LiteralPath $profKey -ErrorAction SilentlyContinue).Description
Check 'TSF 语言配置描述为 TypeInput' ($desc -eq 'TypeInput') "实际: $desc"
$clsidDesc = (Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$clsid" -ErrorAction SilentlyContinue).'(default)'
Check 'TSF CLSID 默认值为 TypeInput' ($clsidDesc -eq 'TypeInput') "实际: $clsidDesc"

$tip = '0804:{99C2EE30-5C57-45A2-9C63-FB54B34FD90A}{99C2EE31-5C57-45A2-9C63-FB54B34FD90A}'
$zh = Get-WinUserLanguageList | Where-Object { $_.LanguageTag -eq 'zh-Hans-CN' } | Select-Object -First 1
Check '中文输入法列表第一项为 TypeInput' ([bool]($zh -and $zh.InputMethodTips.Count -gt 0 -and $zh.InputMethodTips[0] -eq $tip))
$override = (Get-ItemProperty -LiteralPath 'HKCU:\Control Panel\International\User Profile' -ErrorAction SilentlyContinue).InputMethodOverride
Check '默认输入法覆盖项为 TypeInput' ($override -eq $tip) "实际: $override"

Write-Host '=== 快捷方式 ==='
$startup = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Startup'
Check '启动目录存在 TypeInput.lnk' (Test-Path -LiteralPath (Join-Path $startup 'TypeInput.lnk'))
Check '启动目录无旧 清风输入法.lnk' (-not (Test-Path -LiteralPath (Join-Path $startup '清风输入法.lnk')))
$sm = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\TypeInput'
Check '开始菜单目录存在 TypeInput' (Test-Path -LiteralPath $sm)
Check '开始菜单含启动快捷方式' (Test-Path -LiteralPath (Join-Path $sm '启动 TypeInput.lnk'))
Check '开始菜单含卸载快捷方式' (Test-Path -LiteralPath (Join-Path $sm '卸载 TypeInput.lnk'))

Write-Host '=== 运行中服务与 MCP ==='
try {
    $health = Invoke-RestMethod -Uri "http://127.0.0.1:$McpPort/health" -TimeoutSec 5
    Check '健康探针 name=TypeInput' ($health.name -eq 'TypeInput') "实际: $($health.name)"
    Check '健康探针版本匹配' ($health.version -eq $ExpectedVersion) "实际: $($health.version)"
} catch {
    Check '健康探针可访问' $false $_.Exception.Message
}
$token = $env:WIND_MCP_TOKEN
if (-not $token) {
    $tokenFile = Join-Path $env:LOCALAPPDATA 'WindInput\mcp_token'
    if (Test-Path -LiteralPath $tokenFile) { $token = (Get-Content -LiteralPath $tokenFile -Raw).Trim() }
}
try {
    $headers = if ($token) { @{ Authorization = "Bearer $token" } } else { @{} }
    $payload = @{ jsonrpc = '2.0'; id = 1; method = 'tools/call'; params = @{ name = 'ime_get_status'; arguments = @{} } } | ConvertTo-Json -Depth 10 -Compress
    $resp = Invoke-WebRequest -Uri "http://127.0.0.1:$McpPort/mcp" -Method Post -ContentType 'application/json; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($payload)) -Headers $headers -UseBasicParsing -TimeoutSec 10
    $status = ($resp.Content | ConvertFrom-Json).result.structuredContent
    Check 'MCP 状态产品名为 TypeInput' ($status.product_name -eq 'TypeInput') "实际: $($status.product_name)"
    Check 'MCP 状态版本匹配' ($status.version -eq $ExpectedVersion) "实际: $($status.version)"
    Check '悬浮工具栏保持移除' ($status.toolbar_visible -eq $false)
} catch {
    Check 'MCP 状态查询成功' $false $_.Exception.Message
}

Write-Host ''
if ($Failures.Count -gt 0) {
    Write-Host "安装回归检查失败 $($Failures.Count) 项："
    $Failures | ForEach-Object { Write-Host "  - $_" }
    exit 1
}
Write-Host 'INSTALL_REGRESSION_PASSED'

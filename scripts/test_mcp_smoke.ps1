$ErrorActionPreference = 'Stop'
$Root = Split-Path $PSScriptRoot -Parent
$DistDir = Join-Path $Root 'dist'
$ExePath = Join-Path $DistDir 'wind_input.exe'
$Port = 17329
$McpUrl = "http://127.0.0.1:$Port/mcp"
$HealthUrl = "http://127.0.0.1:$Port/health"

function Invoke-Mcp {
    param([string]$Method, [hashtable]$Params = @{}, [int]$Id = 1)
    $payload = @{ jsonrpc = '2.0'; id = $Id; method = $Method; params = $Params } | ConvertTo-Json -Depth 10 -Compress
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($payload)
    $headers = if ($script:Token) { @{ Authorization = "Bearer $script:Token" } } else { @{} }
    $resp = Invoke-WebRequest -Uri $McpUrl -Method Post -ContentType 'application/json; charset=utf-8' -Body $bytes -Headers $headers -UseBasicParsing
    return ($resp.Content | ConvertFrom-Json)
}

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "缺少 $ExePath；请先运行 pwsh ./build.ps1 -Release"
}
New-Item -ItemType File -Path (Join-Path $DistDir 'portable_mode') -Force | Out-Null
$script:Token = $env:WIND_MCP_TOKEN
if (-not $script:Token) {
    $tokenFile = Join-Path $DistDir 'localdata\mcp_token'
    if (Test-Path -LiteralPath $tokenFile) {
        $script:Token = (Get-Content -LiteralPath $tokenFile -Raw).Trim()
    }
}

Write-Host '[1] 启动 MCP 冒烟实例...'
$env:WIND_MCP_PORT = "$Port"
$proc = Start-Process -FilePath $ExePath -WorkingDirectory $DistDir -PassThru
try {
    $ready = $false
    for ($i = 0; $i -lt 80; $i++) {
        if ($proc.HasExited) { throw "wind_input.exe 提前退出，退出码: $($proc.ExitCode)" }
        try {
            $h = Invoke-WebRequest -Uri $HealthUrl -UseBasicParsing -TimeoutSec 2
            if ($h.StatusCode -eq 200) { $ready = $true; break }
        } catch {}
        Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { throw '等待 MCP 服务就绪超时' }

    $init = Invoke-Mcp -Method 'initialize' -Id 1
    if (-not $init.result.serverInfo.name) { throw 'initialize 未返回 serverInfo' }
    $tools = Invoke-Mcp -Method 'tools/list' -Id 2
    if ($tools.result.tools.Count -ne 14) { throw "MCP 工具数量应为 14，实际 $($tools.result.tools.Count)" }

    $status = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_get_status'; arguments = @{} } -Id 3).result.structuredContent
    if ($status.product_name -ne 'TypeInput') { throw "产品名错误: $($status.product_name)" }
    if ($status.toolbar_visible -ne $false) { throw '悬浮工具栏应已移除' }

    $input = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_test_input'; arguments = @{ keys = 'nihc '; reset_after = $true } } -Id 4).result.structuredContent
    if ($input.committed_text -ne '你好') { throw "短词模拟输入预期 你好，实际 $($input.committed_text)" }

    $denied = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_shutdown'; arguments = @{} } -Id 5
    if ($denied.result.isError -ne $true) { throw 'ime_shutdown 未传 confirm 应被拒绝' }

    $shutdown = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_shutdown'; arguments = @{ confirm = $true } } -Id 6
    if (-not $proc.WaitForExit(8000)) { throw '主服务未在 8 秒内优雅退出' }
    Write-Host 'MCP_SMOKE_PASSED'
} finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}

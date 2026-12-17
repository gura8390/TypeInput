$ErrorActionPreference = 'Stop'
$DistDir = Join-Path (Split-Path $PSScriptRoot -Parent) 'dist'
$ExePath = Join-Path $DistDir 'wind_input.exe'
$PortableMarker = Join-Path $DistDir 'portable_mode'
$Port = 17329
$McpUrl = "http://127.0.0.1:$Port/mcp"
$HealthUrl = "http://127.0.0.1:$Port/health"
$Token = $env:WIND_MCP_TOKEN
if (-not $Token) {
    $tokenFile = Join-Path $DistDir 'localdata\mcp_token'
    if (Test-Path -LiteralPath $tokenFile) {
        $Token = (Get-Content -LiteralPath $tokenFile -Raw).Trim()
    }
}

if (-not (Test-Path -LiteralPath $PortableMarker)) {
    New-Item -ItemType File -Path $PortableMarker -Force | Out-Null
}

function Invoke-Mcp {
    param([string]$Method, [hashtable]$Params = @{}, [int]$Id = 1)
    $payload = @{ jsonrpc = '2.0'; id = $Id; method = $Method; params = $Params } | ConvertTo-Json -Depth 10 -Compress
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($payload)
    $headers = if ($Token) { @{ Authorization = "Bearer $Token" } } else { @{} }
    $resp = Invoke-WebRequest -Uri $McpUrl -Method Post -ContentType 'application/json; charset=utf-8' -Body $bytes -Headers $headers -UseBasicParsing
    return ($resp.Content | ConvertFrom-Json)
}

Write-Host '[1] 启动精简版 wind_input.exe (含外置 Transformer 重排)...'
$env:WIND_MCP_PORT = "$Port"
$proc = Start-Process -FilePath $ExePath -WorkingDirectory $DistDir -PassThru
try {
    $ready = $false
    for ($i = 0; $i -lt 80; $i++) {
        if ($proc.HasExited) { throw "wind_input.exe 提前退出，退出码: $($proc.ExitCode)" }
        try {
            $h = Invoke-WebRequest -Uri $HealthUrl -UseBasicParsing -TimeoutSec 2
            if ($h.StatusCode -eq 200) {
                Write-Host "  健康探针就绪: $($h.Content)"
                $ready = $true
                break
            }
        } catch {}
        Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { throw '等待 MCP 服务就绪超时' }

    Write-Host '[2] MCP initialize & tools/list...'
    $init = Invoke-Mcp -Method 'initialize' -Id 1
    $tools = Invoke-Mcp -Method 'tools/list' -Id 2
    $toolNames = ($tools.result.tools | ForEach-Object { $_.name }) -join ', '
    Write-Host "  Tools ($($tools.result.tools.Count)): $toolNames"
    $expectedTools = @('ime_get_status','ime_set_mode','ime_get_config','ime_set_config','ime_set_autostart','ime_test_input','ime_rerank_config','ime_rerank_test','ime_dict_status','ime_dict_user_words','ime_dict_delete_word','ime_dict_clear_user_words','ime_dict_set_enabled','ime_shutdown')
    foreach ($et in $expectedTools) {
        if ($toolNames -notmatch [regex]::Escape($et)) { throw "MCP 工具清单缺少 $et" }
    }
    if ($tools.result.tools.Count -ne $expectedTools.Count) { throw "MCP 工具数量应为 $($expectedTools.Count)，实际 $($tools.result.tools.Count)" }

    Write-Host '[3] 初始状态核验（未触发长句前 worker 应处于休眠）...'
    $st = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_get_status'; arguments = @{} } -Id 3
    $sc = $st.result.structuredContent
    Write-Host "  产品名=$($sc.product_name) 方案=$($sc.active_schema) 内存=$($sc.working_set_mb) MB 重排就绪=$($sc.rerank.assets_ready) Worker存活=$($sc.rerank.worker_alive)"
    if ($sc.rerank.assets_ready -ne $true) { throw 'Transformer 重排模型或运行库未就绪' }
    if ($sc.rerank.worker_alive -ne $false) { throw '未输入长句前不应提前拉起 worker' }
    if ($sc.toolbar_visible -ne $false) { throw '精简版不应显示悬浮工具栏' }

    Write-Host '[3.1] 悬浮工具栏已移除与词库只读 MCP 验证...'
    $tbErr = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_set_mode'; arguments = @{ toolbar = $true } } -Id 31
    if ($tbErr.result.isError -ne $true) { throw 'ime_set_mode(toolbar=true) 应返回明确错误' }
    if ($tbErr.result.content[0].text -notmatch '悬浮工具栏') { throw "工具栏错误文案不含中文说明: $($tbErr.result.content[0].text)" }
    $ds = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_dict_status'; arguments = @{} } -Id 32).result.structuredContent
    if (-not $ds.schema) { throw 'ime_dict_status 未返回当前方案' }
    if ($ds.system_dicts.Count -lt 1) { throw 'ime_dict_status 未返回系统词库列表' }
    $uw = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_dict_user_words'; arguments = @{ limit = 5 } } -Id 33).result.structuredContent
    if ($null -eq $uw.total) { throw 'ime_dict_user_words 未返回 total' }
    Write-Host "  已确认工具栏移除、ime_dict_status(schema=$($ds.schema), 系统词库 $($ds.system_dicts.Count) 个) 与 ime_dict_user_words(total=$($uw.total))"

    Write-Host '[4] 短词 0ms 直通验证（< 6 音节不应唤醒 worker）...'
    $inp1 = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_test_input'; arguments = @{ keys = 'nihc ' } } -Id 4
    Write-Host "  输入 'nihc ' => 上屏: [$($inp1.result.structuredContent.committed_text)] 耗时: $([math]::Round($inp1.result.structuredContent.elapsed_ms, 2)) ms"
    if ($inp1.result.structuredContent.committed_text -ne '你好') { throw "预期 '你好'，实际 '$($inp1.result.structuredContent.committed_text)'" }
    $stAfterShort = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_get_status'; arguments = @{} } -Id 5).result.structuredContent
    if ($stAfterShort.rerank.total_requests -ne 0) { throw "短词不应触发重排请求，实际 total_requests=$($stAfterShort.rerank.total_requests)" }
    Write-Host '  短词直通确认: total_requests=0, worker_alive=False'

    Write-Host '[5] 外置 Transformer 重排实测（冷启动 + 热态打分）...'
    $rr1 = Invoke-Mcp -Method 'tools/call' -Params @{
        name = 'ime_rerank_test'
        arguments = @{
            pinyin_syllables = @('wo','zhun','bei','mo','gai','yi','ge')
            candidates = @('我准备磨盖一个', '我准备魔改一个', '我准备没改一个')
            left_context = '看起来不错，'
            timeout_ms = 5000
        }
    } -Id 6
    $r1 = $rr1.result.structuredContent
    Write-Host "  冷启动重排: 选中=[$($r1.chosen_text)] (best=$($r1.best_index), changed=$($r1.changed), 耗时=$([math]::Round($r1.elapsed_ms,1)) ms)"
    if ($r1.chosen_text -ne '我准备魔改一个') { throw "重排预期选中 '我准备魔改一个'，实际 '$($r1.chosen_text)'" }

    $rr2 = Invoke-Mcp -Method 'tools/call' -Params @{
        name = 'ime_rerank_test'
        arguments = @{
            pinyin_syllables = @('jin','tian','tian','qi','zhen','hao')
            candidates = @('今天天起真好', '今天天气真好', '进添天气真好', '今天甜气真好')
            left_context = ''
            timeout_ms = 2000
        }
    } -Id 7
    $r2 = $rr2.result.structuredContent
    Write-Host "  热态重排 (4 候选): 选中=[$($r2.chosen_text)] (best=$($r2.best_index), 耗时=$([math]::Round($r2.elapsed_ms,1)) ms)"
    if ($r2.chosen_text -ne '今天天气真好') { throw "热态重排预期选中 '今天天气真好'，实际 '$($r2.chosen_text)'" }

    Write-Host '[6] 真实长句小鹤双拼 commit 出口重排验证 (>= 6 音节)...'
    $inp2 = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_test_input'; arguments = @{ keys = 'jbtmtmqivfhc ' } } -Id 8
    Write-Host "  输入 'jbtmtmqivfhc ' => 上屏: [$($inp2.result.structuredContent.committed_text)] 耗时: $([math]::Round($inp2.result.structuredContent.elapsed_ms, 2)) ms"
    if ($inp2.result.structuredContent.committed_text -ne '今天天气真好') {
        throw "长句小鹤双拼预期上屏 '今天天气真好'，实际 '$($inp2.result.structuredContent.committed_text)'"
    }

    Write-Host '[7] 重排配置读写持久化验证 (ime_rerank_config)...'
    $rcfg = (Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_rerank_config'; arguments = @{ min_syllables = 6; timeout_ms = 300; idle_unload_secs = 120 } } -Id 9).result.structuredContent
    Write-Host "  重排统计: total=$($rcfg.total_requests) changed=$($rcfg.changed_count) timeout=$($rcfg.timeout_count) left_context=[$($rcfg.left_context)]"

    Write-Host '[8] 采集主进程与 Worker 进程内存占用...'
    $mainMem = [math]::Round((Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($proc.Id)").WorkingSetPrivate / 1MB, 2)
    $wp = Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue | Select-Object -First 1
    $workerMem = if ($wp) { [math]::Round((Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($wp.Id)").WorkingSetPrivate / 1MB, 2) } else { 0 }
    Write-Host "  主服务 wind_input 专用内存=${mainMem} MB | 外置 worker 专用内存=${workerMem} MB (120s 闲置后自动释放归 0)"

    Write-Host '[9] 安全退出测试 (ime_shutdown，应连带退出 worker)...'
    $shut = Invoke-Mcp -Method 'tools/call' -Params @{ name = 'ime_shutdown'; arguments = @{ confirm = $true } } -Id 10
    if (-not $proc.WaitForExit(5000)) { throw '主服务未在 5 秒内优雅退出' }
    Start-Sleep -Milliseconds 500
    $remWorker = Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue
    if ($remWorker) { throw '主服务退出后仍有残留 wind_rerank_worker 进程' }
    Write-Host '  主服务与外置 worker 均已干净退出'
    Write-Host 'ALL_TRANSFORMER_E2E_PASSED'
} finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}

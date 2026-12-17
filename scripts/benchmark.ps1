#requires -Version 5.1
<#
.SYNOPSIS
  TypeInput 本机性能基准：短词 / 长句提交 / Transformer 重排延迟、内存、CPU。

.DESCRIPTION
  通过运行中的输入法本地 MCP（默认 127.0.0.1:17325）驱动 ime_test_input /
  ime_rerank_test / ime_rerank_config，采集零改动用户词库的基准数据。
  会临时把 rerank.idle_unload_secs 调到 5 秒（测闲置卸载与冷启动），结束时恢复。
  测试期间请勿用同一台机器做其他重负载工作。

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\benchmark.ps1 -OutDir docs\benchmarks\2026-12-17-windows-x64
#>
[CmdletBinding()]
param(
    [int]$Port = 17325,
    [int]$ShortIterations = 2000,
    [int]$LongIterations = 500,
    [int]$RerankIterations = 300,
    [int]$ColdTrials = 3,
    [int]$IdleSeconds = 30,
    [string]$OutDir = ''
)

$ErrorActionPreference = 'Stop'
$Inv = [System.Globalization.CultureInfo]::InvariantCulture
$script:McpUrl = "http://127.0.0.1:$Port/mcp"
$script:HealthUrl = "http://127.0.0.1:$Port/health"
$script:ReqId = 1
$script:McpToken = $env:WIND_MCP_TOKEN
if (-not $script:McpToken) {
    $tokenFile = Join-Path $env:LOCALAPPDATA 'WindInput\mcp_token'
    if (Test-Path -LiteralPath $tokenFile) {
        $script:McpToken = (Get-Content -LiteralPath $tokenFile -Raw).Trim()
    }
}

function Invoke-Mcp {
    param([string]$Method, [hashtable]$Params = @{})
    $id = $script:ReqId
    $script:ReqId++
    $payload = @{ jsonrpc = '2.0'; id = $id; method = $Method; params = $Params } |
        ConvertTo-Json -Depth 12 -Compress
    $headers = @{ Accept = 'application/json, text/event-stream' }
    if ($script:McpToken) { $headers.Authorization = "Bearer $($script:McpToken)" }
    $resp = Invoke-WebRequest -Uri $script:McpUrl -Method Post `
        -ContentType 'application/json; charset=utf-8' `
        -Headers $headers `
        -Body ([System.Text.Encoding]::UTF8.GetBytes($payload)) -UseBasicParsing -TimeoutSec 120
    return ($resp.Content | ConvertFrom-Json -Depth 20)
}

function Invoke-Tool {
    param([string]$Name, [hashtable]$ToolArgs = @{})
    $r = Invoke-Mcp -Method 'tools/call' -Params @{ name = $Name; arguments = $ToolArgs }
    if ($r.error) { throw "MCP 调用失败（$Name）：$($r.error.message)" }
    if ($r.result.isError) { throw "工具 $Name 返回错误：$($r.result.content[0].text)" }
    return $r.result.structuredContent
}

function Get-Status { Invoke-Tool -Name 'ime_get_status' }

function Get-ProcMetric {
    param([string]$Name)
    $p = Get-Process -Name $Name -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $p) { return $null }
    $cim = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($p.Id)" -ErrorAction SilentlyContinue
    return [pscustomobject]@{
        name             = $Name
        pid              = $p.Id
        working_set_mb   = [math]::Round($p.WorkingSet64 / 1MB, 2)
        private_mb       = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
        ws_private_mb    = if ($cim) { [math]::Round([double]$cim.WorkingSetPrivate / 1MB, 2) } else { $null }
        cpu_seconds      = $p.TotalProcessorTime.TotalSeconds
        sampled_at       = (Get-Date).ToString('s')
    }
}

function Get-LatencyStats {
    param([double[]]$Values)
    if (-not $Values -or $Values.Count -eq 0) { return $null }
    $s = @($Values | Sort-Object)
    $n = $s.Count
    function Pct([double]$p) {
        $i = [math]::Ceiling($p / 100.0 * $n) - 1
        if ($i -lt 0) { $i = 0 }
        return $s[$i]
    }
    return [ordered]@{
        count   = $n
        mean    = [math]::Round(($s | Measure-Object -Average).Average, 3)
        min     = [math]::Round($s[0], 3)
        p50     = [math]::Round((Pct 50), 3)
        p90     = [math]::Round((Pct 90), 3)
        p95     = [math]::Round((Pct 95), 3)
        p99     = [math]::Round((Pct 99), 3)
        max     = [math]::Round($s[$n - 1], 3)
    }
}

function Wait-WorkerGone {
    param([int]$TimeoutSec = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        try {
            $st = Get-Status
            if (-not $st.rerank.worker_alive) { return [math]::Round($sw.Elapsed.TotalSeconds, 2) }
        } catch { }
        Start-Sleep -Milliseconds 500
    }
    return -1
}

function Stop-WorkerNow {
    Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    [void](Wait-WorkerGone -TimeoutSec 20)
}

function Write-Csv {
    param([string]$Path, [object[]]$Rows)
    if (-not $Rows -or $Rows.Count -eq 0) { return }
    $Rows | Export-Csv -LiteralPath $Path -NoTypeInformation -Encoding UTF8
}

$startedAt = Get-Date
if (-not $OutDir) { $OutDir = Join-Path (Split-Path -Parent $PSScriptRoot) 'docs\benchmarks\latest' }
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# 0. 健康探针与基准前置
$health = Invoke-WebRequest -Uri $script:HealthUrl -UseBasicParsing -TimeoutSec 10
if ($health.StatusCode -ne 200) { throw "健康探针异常：$($health.StatusCode)" }
$init = Invoke-Mcp -Method 'initialize' -Params @{ protocolVersion = '2024-11-05'; capabilities = @{}; clientInfo = @{ name = 'typeinput-bench'; version = '1.0' } }
$tools = Invoke-Mcp -Method 'tools/list'
$toolCount = $tools.result.tools.Count
$st0 = Get-Status
$origRerank = [ordered]@{
    enabled         = [bool]$st0.rerank.enabled
    min_syllables   = [int]$st0.rerank.min_syllables
    warmup_syllables = [int]$st0.rerank.warmup_syllables
    timeout_ms      = [int]$st0.rerank.timeout_ms
    idle_unload_secs = [int]$st0.rerank.idle_unload_secs
}
Write-Host "[0] 版本=$($st0.version) 工具数=$toolCount 原始重排配置: $($origRerank | ConvertTo-Json -Compress)"

$procInfo = Get-CimInstance Win32_Processor | Select-Object -First 1
$osInfo = Get-CimInstance Win32_OperatingSystem
$envInfo = [ordered]@{
    os                 = "$($osInfo.Caption) $($osInfo.Version)"
    cpu                = "$($procInfo.Name)"
    physical_cores     = [int]$procInfo.NumberOfCores
    logical_processors = [int]$procInfo.NumberOfLogicalProcessors
    total_memory_gb    = [math]::Round($osInfo.TotalVisibleMemorySize / 1048576, 1)
    product            = $st0.product_name
    version            = $st0.version
    active_schema      = $st0.active_schema
    shuangpin_layout   = $st0.shuangpin_layout
    mcp_url            = $script:McpUrl
    tool_count         = $toolCount
    started_at         = $startedAt.ToString('yyyy-MM-dd HH:mm:ss')
}
Write-Host "[0] 环境: $($envInfo.os) | $($envInfo.cpu) | $($envInfo.logical_processors) 逻辑线程 | $($envInfo.total_memory_gb) GB"

$result = [ordered]@{
    environment = $envInfo
    phases      = [ordered]@{}
    restore     = $null
}

# 临时配置：5 秒闲置卸载，便于测冷启动与自然卸载
[void](Invoke-Tool -Name 'ime_rerank_config' -ToolArgs @{ idle_unload_secs = 5 })
Stop-WorkerNow

try {
    # 1. 空闲基线（无 worker）
    Write-Host "[1] 空闲基线 ${IdleSeconds}s ..."
    $m1 = Get-ProcMetric -Name 'wind_input'
    $cpu1 = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $IdleSeconds
    $sw.Stop()
    $cpu2 = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $m2 = Get-ProcMetric -Name 'wind_input'
    $stIdle = Get-Status
    $logical = [double]$envInfo.logical_processors
    $result.phases.idle = [ordered]@{
        seconds                 = [math]::Round($sw.Elapsed.TotalSeconds, 2)
        service_memory          = $m2
        worker_process_present  = [bool](Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue)
        worker_alive            = [bool]$stIdle.rerank.worker_alive
        service_cpu_seconds     = [math]::Round($cpu2 - $cpu1, 4)
        service_cpu_percent_one_core = [math]::Round(($cpu2 - $cpu1) / $sw.Elapsed.TotalSeconds * 100.0, 3)
        service_cpu_percent_total    = [math]::Round(($cpu2 - $cpu1) / $sw.Elapsed.TotalSeconds / $logical * 100.0, 3)
    }
    Write-Host "    wind_input 专用工作集=$($m2.ws_private_mb) MB 私有=$($m2.private_mb) MB 空闲 CPU(单核当量)=$($result.phases.idle.service_cpu_percent_one_core)% worker存活=$($stIdle.rerank.worker_alive)"

    # 2. 短词（< min_syllables，直通不唤醒 worker）
    Write-Host "[2] 短词延迟：$ShortIterations 次（预热 50 次）..."
    for ($i = 0; $i -lt 50; $i++) { [void](Invoke-Tool -Name 'ime_test_input' -ToolArgs @{ keys = 'nihc '; reset_after = $true }) }
    $reqBefore = (Get-Status).rerank.total_requests
    $shortRows = New-Object System.Collections.Generic.List[object]
    $shortVals = New-Object System.Collections.Generic.List[double]
    $shortClient = New-Object System.Collections.Generic.List[double]
    $shortTextOk = 0
    $cpuA = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $wallA = [System.Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $ShortIterations; $i++) {
        $cw = [System.Diagnostics.Stopwatch]::StartNew()
        $r = Invoke-Tool -Name 'ime_test_input' -ToolArgs @{ keys = 'nihc '; reset_after = $true }
        $cw.Stop()
        if ($r.committed_text -eq '你好') { $shortTextOk++ }
        $shortVals.Add([double]$r.elapsed_ms)
        $shortClient.Add($cw.Elapsed.TotalMilliseconds)
        $shortRows.Add([pscustomobject]@{
            iteration   = $i + 1
            server_ms   = ([double]$r.elapsed_ms).ToString('F3', $Inv)
            client_ms   = $cw.Elapsed.TotalMilliseconds.ToString('F3', $Inv)
            committed   = $r.committed_text
        })
    }
    $wallA.Stop()
    $cpuB = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $mShort = Get-ProcMetric -Name 'wind_input'
    $stShort = Get-Status
    $result.phases.short_word = [ordered]@{
        input               = 'nihc '
        expected            = '你好'
        correct_count       = $shortTextOk
        iterations          = $ShortIterations
        server_elapsed_ms   = (Get-LatencyStats -Values $shortVals.ToArray())
        client_roundtrip_ms = (Get-LatencyStats -Values $shortClient.ToArray())
        wall_seconds        = [math]::Round($wallA.Elapsed.TotalSeconds, 2)
        service_cpu_seconds = [math]::Round($cpuB - $cpuA, 4)
        service_cpu_percent_one_core = [math]::Round(($cpuB - $cpuA) / $wallA.Elapsed.TotalSeconds * 100.0, 3)
        service_cpu_percent_total    = [math]::Round(($cpuB - $cpuA) / $wallA.Elapsed.TotalSeconds / $logical * 100.0, 3)
        service_memory      = $mShort
        rerank_requests_delta = [int]((Get-Status).rerank.total_requests - $reqBefore)
        worker_alive        = [bool]$stShort.rerank.worker_alive
    }
    Write-Csv -Path (Join-Path $OutDir 'short_latency.csv') -Rows $shortRows.ToArray()
    Write-Host "    服务端 elapsed_ms: p50=$($result.phases.short_word.server_elapsed_ms.p50) p95=$($result.phases.short_word.server_elapsed_ms.p95) p99=$($result.phases.short_word.server_elapsed_ms.p99) max=$($result.phases.short_word.server_elapsed_ms.max) | 正确 $shortTextOk/$ShortIterations | worker存活=$($stShort.rerank.worker_alive)"

    # 3. 重排直调：冷启动 + 热态
    Write-Host "[3] 重排直调：冷启动 $ColdTrials 次 + 热态 $RerankIterations 次..."
    $coldCandidates = @('我准备磨盖一个', '我准备魔改一个', '我准备没改一个')
    $coldSyllables = @('wo', 'zhun', 'bei', 'mo', 'gai', 'yi', 'ge')
    $coldRows = New-Object System.Collections.Generic.List[object]
    $coldVals = New-Object System.Collections.Generic.List[double]
    for ($t = 0; $t -lt $ColdTrials; $t++) {
        Stop-WorkerNow
        $cw = [System.Diagnostics.Stopwatch]::StartNew()
        $r = Invoke-Tool -Name 'ime_rerank_test' -ToolArgs @{
            pinyin_syllables = $coldSyllables
            candidates       = $coldCandidates
            left_context     = '看起来不错，'
            timeout_ms       = 8000
        }
        $cw.Stop()
        $coldVals.Add([double]$r.elapsed_ms)
        $coldRows.Add([pscustomobject]@{
            trial       = $t + 1
            server_ms   = ([double]$r.elapsed_ms).ToString('F3', $Inv)
            client_ms   = $cw.Elapsed.TotalMilliseconds.ToString('F3', $Inv)
            chosen      = $r.chosen_text
            model_warm  = $false
        })
    }
    $warmCandidates = @('今天天起真好', '今天天气真好', '进添天气真好', '今天甜气真好')
    $warmSyllables = @('jin', 'tian', 'tian', 'qi', 'zhen', 'hao')
    for ($i = 0; $i -lt 5; $i++) {
        [void](Invoke-Tool -Name 'ime_rerank_test' -ToolArgs @{ pinyin_syllables = $warmSyllables; candidates = $warmCandidates; left_context = ''; timeout_ms = 3000 })
    }
    $warmRows = New-Object System.Collections.Generic.List[object]
    $warmVals = New-Object System.Collections.Generic.List[double]
    $warmOk = 0
    $cpuA = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $wallA = [System.Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $RerankIterations; $i++) {
        $cw = [System.Diagnostics.Stopwatch]::StartNew()
        $r = Invoke-Tool -Name 'ime_rerank_test' -ToolArgs @{ pinyin_syllables = $warmSyllables; candidates = $warmCandidates; left_context = ''; timeout_ms = 3000 }
        $cw.Stop()
        if ($r.chosen_text -eq '今天天气真好') { $warmOk++ }
        $warmVals.Add([double]$r.elapsed_ms)
        $warmRows.Add([pscustomobject]@{
            iteration   = $i + 1
            server_ms   = ([double]$r.elapsed_ms).ToString('F3', $Inv)
            client_ms   = $cw.Elapsed.TotalMilliseconds.ToString('F3', $Inv)
            chosen      = $r.chosen_text
        })
    }
    $wallA.Stop()
    $cpuB = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $mRerank = Get-ProcMetric -Name 'wind_rerank_worker'
    $stRerank = Get-Status
    $result.phases.rerank_direct = [ordered]@{
        cold_trials = $ColdTrials
        cold_elapsed_ms = (Get-LatencyStats -Values $coldVals.ToArray())
        cold_rows = $coldRows.ToArray()
        warm_iterations = $RerankIterations
        warm_correct_count = $warmOk
        warm_expected = '今天天气真好'
        warm_elapsed_ms = (Get-LatencyStats -Values $warmVals.ToArray())
        wall_seconds = [math]::Round($wallA.Elapsed.TotalSeconds, 2)
        service_cpu_seconds = [math]::Round($cpuB - $cpuA, 4)
        service_cpu_percent_one_core = [math]::Round(($cpuB - $cpuA) / $wallA.Elapsed.TotalSeconds * 100.0, 3)
        worker_memory = $mRerank
        worker_alive = [bool]$stRerank.rerank.worker_alive
        model_loaded = [bool]$stRerank.rerank.model_loaded
    }
    Write-Csv -Path (Join-Path $OutDir 'rerank_cold.csv') -Rows $coldRows.ToArray()
    Write-Csv -Path (Join-Path $OutDir 'rerank_warm.csv') -Rows $warmRows.ToArray()
    Write-Host "    冷启动 p50=$($result.phases.rerank_direct.cold_elapsed_ms.p50) ms | 热态 p50=$($result.phases.rerank_direct.warm_elapsed_ms.p50) p95=$($result.phases.rerank_direct.warm_elapsed_ms.p95) ms | 正确 $warmOk/$RerankIterations | worker 专用=$($mRerank.ws_private_mb) MB"

    # 4. 长句 commit 出口重排（6 音节：今天天气真好）
    Write-Host "[4] 长句提交延迟：$LongIterations 次（预热 10 次）..."
    for ($i = 0; $i -lt 10; $i++) { [void](Invoke-Tool -Name 'ime_test_input' -ToolArgs @{ keys = 'jbtmtmqivfhc '; reset_after = $true }) }
    $longRows = New-Object System.Collections.Generic.List[object]
    $longVals = New-Object System.Collections.Generic.List[double]
    $longTextOk = 0
    $longMemSamples = New-Object System.Collections.Generic.List[object]
    $cpuA = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $wallA = [System.Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $LongIterations; $i++) {
        $r = Invoke-Tool -Name 'ime_test_input' -ToolArgs @{ keys = 'jbtmtmqivfhc '; reset_after = $true }
        if ($r.committed_text -eq '今天天气真好') { $longTextOk++ }
        $longVals.Add([double]$r.elapsed_ms)
        $longRows.Add([pscustomobject]@{
            iteration = $i + 1
            server_ms = ([double]$r.elapsed_ms).ToString('F3', $Inv)
            committed = $r.committed_text
        })
        if (($i + 1) % 25 -eq 0) {
            $mp = Get-ProcMetric -Name 'wind_input'
            $mw = Get-ProcMetric -Name 'wind_rerank_worker'
            $longMemSamples.Add([pscustomobject]@{
                iteration            = $i + 1
                service_ws_private_mb = $mp.ws_private_mb
                service_private_mb   = $mp.private_mb
                worker_ws_private_mb = if ($mw) { $mw.ws_private_mb } else { 0 }
                worker_private_mb    = if ($mw) { $mw.private_mb } else { 0 }
            })
        }
    }
    $wallA.Stop()
    $cpuB = (Get-Process -Name 'wind_input' -ErrorAction Stop | Select-Object -First 1).TotalProcessorTime.TotalSeconds
    $mLong = Get-ProcMetric -Name 'wind_input'
    $mLongWorker = Get-ProcMetric -Name 'wind_rerank_worker'
    $stLong = Get-Status
    $longMemSamplesArr = $longMemSamples.ToArray()
    $peakService = if ($longMemSamplesArr.Count) { ($longMemSamplesArr | Measure-Object -Property service_ws_private_mb -Maximum).Maximum } else { $null }
    $peakWorker = if ($longMemSamplesArr.Count) { ($longMemSamplesArr | Measure-Object -Property worker_ws_private_mb -Maximum).Maximum } else { $null }
    $result.phases.long_commit = [ordered]@{
        input               = 'jbtmtmqivfhc '
        expected            = '今天天气真好'
        correct_count       = $longTextOk
        iterations          = $LongIterations
        elapsed_ms          = (Get-LatencyStats -Values $longVals.ToArray())
        wall_seconds        = [math]::Round($wallA.Elapsed.TotalSeconds, 2)
        service_cpu_seconds = [math]::Round($cpuB - $cpuA, 4)
        service_cpu_percent_one_core = [math]::Round(($cpuB - $cpuA) / $wallA.Elapsed.TotalSeconds * 100.0, 3)
        service_cpu_percent_total    = [math]::Round(($cpuB - $cpuA) / $wallA.Elapsed.TotalSeconds / $logical * 100.0, 3)
        service_memory      = $mLong
        worker_memory       = $mLongWorker
        peak_service_ws_private_mb = $peakService
        peak_worker_ws_private_mb  = $peakWorker
        memory_samples      = $longMemSamplesArr
        rerank_total_requests = [int]$stLong.rerank.total_requests
        rerank_changed_count  = [int]$stLong.rerank.changed_count
        rerank_timeout_count  = [int]$stLong.rerank.timeout_count
        left_context_len_chars = ($stLong.rerank.left_context | Measure-Object -Character).Characters
    }
    Write-Csv -Path (Join-Path $OutDir 'long_latency.csv') -Rows $longRows.ToArray()
    Write-Csv -Path (Join-Path $OutDir 'memory_samples.csv') -Rows $longMemSamplesArr
    Write-Host "    elapsed_ms: p50=$($result.phases.long_commit.elapsed_ms.p50) p95=$($result.phases.long_commit.elapsed_ms.p95) p99=$($result.phases.long_commit.elapsed_ms.p99) max=$($result.phases.long_commit.elapsed_ms.max) | 正确 $longTextOk/$LongIterations | 服务 专用=$($mLong.ws_private_mb) MB / worker 专用=$($mLongWorker.ws_private_mb) MB | 峰值 服务=$peakService MB worker=$peakWorker MB"

    # 5. 闲置自动卸载（当前 worker 以 5s 参数启动）
    Write-Host "[5] 验证闲置卸载（idle=5s）..."
    $swUnload = [System.Diagnostics.Stopwatch]::StartNew()
    $unloadSecs = Wait-WorkerGone -TimeoutSec 40
    $swUnload.Stop()
    Start-Sleep -Milliseconds 300
    $mAfterUnload = Get-ProcMetric -Name 'wind_input'
    $stAfterUnload = Get-Status
    $result.phases.idle_unload = [ordered]@{
        configured_idle_unload_secs = 5
        seconds_until_status_dead   = $unloadSecs
        wall_seconds_since_poll     = [math]::Round($swUnload.Elapsed.TotalSeconds, 2)
        worker_process_present      = [bool](Get-Process -Name 'wind_rerank_worker' -ErrorAction SilentlyContinue)
        worker_alive                = [bool]$stAfterUnload.rerank.worker_alive
        model_loaded                = [bool]$stAfterUnload.rerank.model_loaded
        service_memory              = $mAfterUnload
    }
    Write-Host "    $(if ($unloadSecs -ge 0) { "worker 在轮询 $unloadSecs s 内退出（含 manager 10s 轮询）" } else { '40s 内未观察到 worker 退出' }) | 服务专用=$($mAfterUnload.ws_private_mb) MB"

    # 6. 控制面板基线内存（可选）
    Write-Host "[6] 控制面板内存（可选）..."
    $svcPath = (Get-Process -Name 'wind_input' -ErrorAction SilentlyContinue | Select-Object -First 1).Path
    $panelExe = if ($svcPath) { Join-Path (Split-Path -Parent $svcPath) 'wind_panel.exe' } else { $null }
    if ($panelExe -and (Test-Path -LiteralPath $panelExe)) {
        $panel = Start-Process -FilePath $panelExe -ArgumentList '--tab', 'settings' -PassThru
        Start-Sleep -Seconds 2
        $mp = Get-ProcMetric -Name 'wind_panel'
        $panelBranch = $panel.MainWindowHandle
        Stop-Process -Id $panel.Id -Force -ErrorAction SilentlyContinue
        $result.phases.panel = [ordered]@{
            exe       = 'wind_panel.exe'
            tab       = 'settings'
            memory    = $mp
            alive_after_launch = [bool]$panel
        }
        Write-Host "    wind_panel 专用=$($mp.ws_private_mb) MB 私有=$($mp.private_mb) MB"
    } else {
        $result.phases.panel = $null
        Write-Host "    未找到 wind_panel.exe，跳过。"
    }
}
finally {
    # 恢复原始重排配置与 worker（恢复配置后，当前 worker 若仍带旧参数，会按其 5s 闲置后退出，下次以恢复值启动）
    Write-Host "[7] 恢复重排配置..."
    try {
        $restored = Invoke-Tool -Name 'ime_rerank_config' -ToolArgs @{
            enabled          = $origRerank.enabled
            min_syllables    = $origRerank.min_syllables
            warmup_syllables = $origRerank.warmup_syllables
            timeout_ms       = $origRerank.timeout_ms
            idle_unload_secs = $origRerank.idle_unload_secs
        }
        $result.restore = [ordered]@{
            ok = $true
            config = [ordered]@{
                enabled = $restored.enabled
                min_syllables = $restored.min_syllables
                warmup_syllables = $restored.warmup_syllables
                timeout_ms = $restored.timeout_ms
                idle_unload_secs = $restored.idle_unload_secs
            }
        }
    } catch {
        $result.restore = [ordered]@{ ok = $false; error = "$($_.Exception.Message)" }
    }
    if (Get-Process -Name 'wind_panel' -ErrorAction SilentlyContinue) {
        Get-Process -Name 'wind_panel' -ErrorAction SilentlyContinue | Where-Object { $_.StartTime -gt $startedAt } | Stop-Process -Force -ErrorAction SilentlyContinue
    }
}

$result.environment.finished_at = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
$result.environment.total_wall_seconds = [math]::Round(((Get-Date) - $startedAt).TotalSeconds, 1)

$summaryJson = Join-Path $OutDir 'summary.json'
$result | ConvertTo-Json -Depth 14 | Set-Content -LiteralPath $summaryJson -Encoding UTF8

# Markdown 摘要
function Fmt([object]$v) { if ($null -eq $v) { return '—' } return "$v" }
$md = New-Object System.Collections.Generic.List[string]
$md.Add('# TypeInput 性能基准结果')
$md.Add('')
$md.Add("- 运行环境：$($envInfo.os) / $($envInfo.cpu) / $($envInfo.logical_processors) 逻辑线程 / $($envInfo.total_memory_gb) GB")
$md.Add("- 版本：$($envInfo.version)；方案：$($envInfo.active_schema)（$($envInfo.shuangpin_layout)）；MCP：$($envInfo.mcp_url)")
$md.Add("- 开始：$($envInfo.started_at)；总耗时：$($result.environment.total_wall_seconds) s")
$md.Add('')
$md.Add('## 时延（服务端 elapsed_ms）')
$md.Add('')
$md.Add('| 场景 | 次数 | 正确 | mean | p50 | p90 | p95 | p99 | max |')
$md.Add('| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |')
foreach ($ph in @(
    @{ label = '短词 nihc '; key = 'short_word'; statsKey = 'server_elapsed_ms'; ok = "$($result.phases.short_word.correct_count)/$($result.phases.short_word.iterations)" },
    @{ label = '重排直调（冷启动，含加载）'; key = 'rerank_direct'; statsKey = 'cold_elapsed_ms'; ok = "—" },
    @{ label = '重排直调（热态 4 候选）'; key = 'rerank_direct'; statsKey = 'warm_elapsed_ms'; ok = "$($result.phases.rerank_direct.warm_correct_count)/$($result.phases.rerank_direct.warm_iterations)" },
    @{ label = '长句提交（6 音节 + 重排）'; key = 'long_commit'; statsKey = 'elapsed_ms'; ok = "$($result.phases.long_commit.correct_count)/$($result.phases.long_commit.iterations)" }
)) {
    $phase = $result.phases[$ph.key]
    if (-not $phase) { continue }
    $s = $phase[$ph.statsKey]
    if (-not $s) { continue }
    $md.Add("| $($ph.label) | $($s.count) | $($ph.ok) | $($s.mean) | $($s.p50) | $($s.p90) | $($s.p95) | $($s.p99) | $($s.max) |")
}
$md.Add('')
$md.Add('## 内存（任务管理器口径：专用工作集 / 私有提交）')
$md.Add('')
$md.Add('| 进程 / 状态 | 专用工作集 MB | 私有提交 MB | 工作集 MB |')
$md.Add('| --- | ---: | ---: | ---: |')
$i = $result.phases.idle
$md.Add("| wind_input（空闲） | $(Fmt $i.service_memory.ws_private_mb) | $(Fmt $i.service_memory.private_mb) | $(Fmt $i.service_memory.working_set_mb) |")
$l = $result.phases.long_commit
$md.Add("| wind_input（长句负载后） | $(Fmt $l.service_memory.ws_private_mb) | $(Fmt $l.service_memory.private_mb) | $(Fmt $l.service_memory.working_set_mb) |")
$md.Add("| wind_rerank_worker（热态） | $(Fmt $l.worker_memory.ws_private_mb) | $(Fmt $l.worker_memory.private_mb) | $(Fmt $l.worker_memory.working_set_mb) |")
$u = $result.phases.idle_unload
$md.Add("| wind_input（worker 闲置卸载后） | $(Fmt $u.service_memory.ws_private_mb) | $(Fmt $u.service_memory.private_mb) | $(Fmt $u.service_memory.working_set_mb) |")
if ($result.phases.panel) { $md.Add("| wind_panel（常用设置页） | $(Fmt $result.phases.panel.memory.ws_private_mb) | $(Fmt $result.phases.panel.memory.private_mb) | $(Fmt $result.phases.panel.memory.working_set_mb) |") }
$md.Add('')
$md.Add('## CPU 与闲置卸载')
$md.Add('')
$md.Add("- wind_input 空闲 ${IdleSeconds}s：CPU 单核当量 $($i.service_cpu_percent_one_core)%，整机 $($i.service_cpu_percent_total)%")
$md.Add("- wind_input 短词负载：CPU 单核当量 $($result.phases.short_word.service_cpu_percent_one_core)%，整机 $($result.phases.short_word.service_cpu_percent_total)%")
$md.Add("- wind_input 长句负载：CPU 单核当量 $($l.service_cpu_percent_one_core)%，整机 $($l.service_cpu_percent_total)%（外置 worker 的 CPU 另计）")
$md.Add("- idle_unload_secs=5 时，worker 在状态轮询 $($u.seconds_until_status_dead) s 内标记退出；进程残留=$($u.worker_process_present)")
$md.Add('')
$md.Add('> 说明：短词/长句为 MCP `ime_test_input` 模拟按键的服务端处理耗时（不含 TSF 跨进程与真实宿主渲染）；重排直调为 `ime_rerank_test`。CPU 为进程 `TotalProcessorTime` 增量。')
$mdPath = Join-Path $OutDir 'summary.md'
$md | Set-Content -LiteralPath $mdPath -Encoding UTF8

Write-Host "[完成] 输出目录：$OutDir"
Write-Host "  summary.md / summary.json / short_latency.csv / rerank_cold.csv / rerank_warm.csv / long_latency.csv / memory_samples.csv"

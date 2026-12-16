param(
    [switch]$Release,
    [switch]$Check,
    [switch]$SkipTsf,
    [switch]$FetchDicts
)

$ErrorActionPreference = 'Stop'
$Root = $PSScriptRoot

# 1. 加载 MSVC x64 构建环境（仅当前进程，不修改全局 PATH）
$vcvars = 'C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat'
if (-not (Test-Path -LiteralPath $vcvars)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path -LiteralPath $vswhere) {
        $vsPath = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        $vcvars = Join-Path $vsPath 'VC\Auxiliary\Build\vcvars64.bat'
    }
}
if (-not (Test-Path -LiteralPath $vcvars)) {
    throw '未找到 MSVC C++ Build Tools (vcvars64.bat)。'
}
& cmd.exe /d /c "call `"$vcvars`" >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') {
        [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process')
    }
}

$cmake = 'C:\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
$ninjaDir = 'C:\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja'
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
$sdkBase = 'D:\codex\05-环境\YuYbUuRu-build\windows-sdk-x64\c'
$sdkCpp = 'D:\codex\05-环境\YuYbUuRu-build\windows-sdk-cpp\c'

$installedSdk = if ($env:WindowsSdkDir -and $env:WindowsSDKVersion) {
    Join-Path $env:WindowsSdkDir ("Lib\" + $env:WindowsSDKVersion.TrimEnd('\'))
} else { $null }

if (-not ($installedSdk -and (Test-Path -LiteralPath (Join-Path $installedSdk 'um\x64\kernel32.lib')))) {
    $env:LIB = (Join-Path $sdkBase 'um\x64') + ';' + (Join-Path $sdkBase 'ucrt\x64') + ';' + $env:LIB
    $env:INCLUDE = (Join-Path $sdkCpp 'Include\10.0.28000.0\um') + ';' +
                   (Join-Path $sdkCpp 'Include\10.0.28000.0\shared') + ';' +
                   (Join-Path $sdkCpp 'Include\10.0.28000.0\ucrt') + ';' +
                   (Join-Path $sdkCpp 'Include\10.0.28000.0\winrt') + ';' + $env:INCLUDE
    $env:PATH = (Join-Path $sdkCpp 'bin\10.0.28000.0\x64') + ';' + $env:PATH
    $env:RC = Join-Path $sdkCpp 'bin\10.0.28000.0\x64\rc.exe'
}
$env:PATH = $cargoBin + ';' + $ninjaDir + ';' + $env:PATH

# 2. 按需下载开源白霜拼音词库（rime-frost）
$pinyinDir = Join-Path $Root 'data\schemas\pinyin'
$frostMain = Join-Path $pinyinDir 'rime_frost.dict.yaml'
if ($FetchDicts -or -not (Test-Path -LiteralPath $frostMain)) {
    Write-Host '[1/3] 准备白霜拼音词库 (rime-frost)...'
    $cnDir = Join-Path $pinyinDir 'cn_dicts'
    New-Item -ItemType Directory -Force -Path $cnDir | Out-Null
    $baseUrl = 'https://raw.githubusercontent.com/gaboolic/rime-frost/master'
    $files = @(
        @{ Url = "$baseUrl/rime_frost.dict.yaml"; Dst = $frostMain },
        @{ Url = "$baseUrl/cn_dicts/8105.dict.yaml"; Dst = (Join-Path $cnDir '8105.dict.yaml') },
        @{ Url = "$baseUrl/cn_dicts/41448.dict.yaml"; Dst = (Join-Path $cnDir '41448.dict.yaml') },
        @{ Url = "$baseUrl/cn_dicts/base.dict.yaml"; Dst = (Join-Path $cnDir 'base.dict.yaml') },
        @{ Url = "$baseUrl/cn_dicts/ext.dict.yaml"; Dst = (Join-Path $cnDir 'ext.dict.yaml') }
    )
    foreach ($f in $files) {
        if (-not (Test-Path -LiteralPath $f.Dst)) {
            Write-Host "  下载 $($f.Url)"
            Invoke-WebRequest -Uri $f.Url -OutFile $f.Dst -UseBasicParsing
        }
    }
}

# 3. 编译冻结版 wind_tsf.dll (x64)
if (-not $SkipTsf -and -not $Check) {
    Write-Host '[2/3] 编译 wind_tsf.dll (x64)...'
    $tsfBuildDir = Join-Path $Root 'build\tsf-x64'
    $tsfOutDir = Join-Path $Root 'build\out-x64'
    & $cmake -S (Join-Path $Root 'wind_tsf') -B $tsfBuildDir -G Ninja -DCMAKE_BUILD_TYPE=Release "-DWIND_TSF_OUTPUT_DIR=$tsfOutDir"
    if ($LASTEXITCODE -ne 0) { throw "CMake configure 失败 ($LASTEXITCODE)" }
    & $cmake --build $tsfBuildDir
    if ($LASTEXITCODE -ne 0) { throw "wind_tsf 编译失败 ($LASTEXITCODE)" }
}

# 4. 编译精简版 wind_service (wind_input.exe) 与外置重排 worker (wind_rerank_worker.exe)
Write-Host '[3/4] 编译精简版 wind_input.exe 与 wind_rerank_worker.exe...'
$manifest = Join-Path $Root 'wind_input\Cargo.toml'
if ($Check) {
    & cargo check --manifest-path $manifest -p wind_service -p wind_rerank_worker -p wind_panel
    if ($LASTEXITCODE -ne 0) { throw "cargo check 失败 ($LASTEXITCODE)" }
    exit 0
}

$profile = if ($Release) { '--release' } else { '--profile=dev-variant' }
& cargo build --manifest-path $manifest -p wind_service $profile
if ($LASTEXITCODE -ne 0) { throw "wind_service 编译失败 ($LASTEXITCODE)" }
& cargo build --manifest-path $manifest -p wind_rerank_worker --release
if ($LASTEXITCODE -ne 0) { throw "wind_rerank_worker 编译失败 ($LASTEXITCODE)" }
& cargo build --manifest-path $manifest -p wind_panel --release
if ($LASTEXITCODE -ne 0) { throw "wind_panel 编译失败 ($LASTEXITCODE)" }

# 5. 打包 dist 便携运行目录
Write-Host '[4/4] 组装便携运行目录 dist/...'
$distDir = Join-Path $Root 'dist'
$distPrefix = $distDir.TrimEnd('\') + '\'
# 只停止从 dist/ 运行的实例；标准安装版（C:\Program Files\TypeInput）仍在服务用户，不能误杀。
Get-Process -Name 'wind_input','wind_rerank_worker','wind_panel' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($distPrefix, [System.StringComparison]::OrdinalIgnoreCase) } |
    Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
$exeSrc = if ($Release) {
    Join-Path $Root 'wind_input\target\release\wind_input.exe'
} else {
    Join-Path $Root 'wind_input\target\dev-variant\wind_input.exe'
}
Copy-Item -LiteralPath $exeSrc -Destination (Join-Path $distDir 'wind_input.exe') -Force
Copy-Item -LiteralPath (Join-Path $Root 'wind_input\target\release\wind_rerank_worker.exe') -Destination (Join-Path $distDir 'wind_rerank_worker.exe') -Force
Copy-Item -LiteralPath (Join-Path $Root 'wind_input\target\release\wind_panel.exe') -Destination (Join-Path $distDir 'wind_panel.exe') -Force
$tsfDll = Join-Path $Root 'build\out-x64\wind_tsf.dll'
$tsfDst = Join-Path $distDir 'wind_tsf.dll'
if (Test-Path -LiteralPath $tsfDll) {
    $needCopy = $true
    if (Test-Path -LiteralPath $tsfDst) {
        if ((Get-FileHash -LiteralPath $tsfDll -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $tsfDst -Algorithm SHA256).Hash) {
            $needCopy = $false
        }
    }
    if ($needCopy) {
        Copy-Item -LiteralPath $tsfDll -Destination $tsfDst -Force
    }
}

$distData = Join-Path $distDir 'data'
if (Test-Path -LiteralPath $distData) { Remove-Item -LiteralPath $distData -Recurse -Force }
Copy-Item -LiteralPath (Join-Path $Root 'data') -Destination $distData -Recurse -Force
Copy-Item -LiteralPath (Join-Path $Root '使用与MCP说明.md') -Destination (Join-Path $distDir '使用与MCP说明.md') -Force

# 拷贝纯 CPU llama 运行库与量化中文 GGUF 模型（如存在）
$rtSrc = Join-Path $Root 'runtime\llama'
if (Test-Path -LiteralPath $rtSrc) {
    $rtDst = Join-Path $distDir 'runtime\llama'
    New-Item -ItemType Directory -Force -Path $rtDst | Out-Null
    Copy-Item -Path (Join-Path $rtSrc '*.dll') -Destination $rtDst -Force
}
$modelSrc = Join-Path $Root 'models\qwen2.5-0.5b-instruct-q4_k_m.gguf'
if (Test-Path -LiteralPath $modelSrc) {
    $modelDstDir = Join-Path $distDir 'models'
    New-Item -ItemType Directory -Force -Path $modelDstDir | Out-Null
    $modelDst = Join-Path $modelDstDir 'qwen2.5-0.5b-instruct-q4_k_m.gguf'
    if (-not (Test-Path -LiteralPath $modelDst)) {
        Copy-Item -LiteralPath $modelSrc -Destination $modelDst -Force
    }
}
New-Item -ItemType File -Path (Join-Path $distDir 'portable_mode') -Force | Out-Null

Write-Host "构建完成: $distDir"
Get-ChildItem -LiteralPath $distDir -File | Select-Object Name, Length | Format-Table -AutoSize

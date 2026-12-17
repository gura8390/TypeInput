# TypeInput

面向 Windows 10/11 的极简、低内存中文双拼输入法，采用 **“保留上游 TSF 外壳并完成 TypeInput 品牌化 + 精简 Rust 核心 + 外置本地 Transformer 整句重排”** 架构。

> **致谢与上游归属**
> 本项目基于开源项目 **[清风输入法（WindInput）](https://github.com/huanfeng/WindInput)**（作者：**huanfeng**，GNU GPL v3）进行二次开发与深度裁剪。
> 衷心感谢 **huanfeng** 及 WindInput 社区在 Windows TSF（COM 生命周期、AppContainer 沙盒权限、高分屏 DPI 与现代宿主兼容）以及 Rust 拼音/双拼解码引擎上打下的扎实底座！
> 本仓库完整保留原版 [LICENSE](LICENSE)（GPL-3.0）与 [NOTICE.md](NOTICE.md)，并在上游 `wind_tsf` C++ 外壳基础上完成产品名称、图标与界面文案的 TypeInput 品牌化。
> 同时感谢 **[白霜拼音（rime-frost）](https://github.com/gaboolic/rime-frost)** 提供高质量开源中文词库，以及 **Qwen2.5** 与 **llama.cpp** 社区提供的端侧推理生态。
>
> **本项目是清风输入法（WindInput）的非官方分支，与原项目及其作者无关。**

---

## 下载与安装

优先从 [GitHub Releases](https://github.com/gura8390/TypeInput/releases) 下载，发布说明会同时给出各包大小与 SHA-256：

- **推荐默认：轻量便携包 `Lite-NoModel`（约 24 MB）**。解压后运行 `注册并启动输入法.bat`；不含 491 MB 模型，输入与 MCP 功能完整。需要整句重排时在解压目录运行 `pwsh -File .\fetch-model.ps1`（校验 SHA-256 后写入 `models/`，重启服务即可）。
- **标准安装器**：解压 `Installer.zip` 后运行 `TypeInputSetup.exe`，默认安装到 `C:\Program Files\TypeInput`；当前安装包随附模型，也可用 `scripts\fetch-model.ps1` 按需补齐到轻量安装目录。
- **完整便携包 `Portable`**：含模型与 CPU 运行库，适合离线开箱即用。
- 当前发布版本未做 Authenticode 代码签名（没有可用证书），Windows 可能给出 SmartScreen 提示；请核对哈希，签名流程见 [docs/SIGNING.md](docs/SIGNING.md)。更新检查可运行 `pwsh -File .\scripts\check-update.ps1`（不自动安装）。

---

## 一、设计理念与核心特性

传统 Windows AI 输入法往往存在“模型全天候常驻占用数百 MB 内存”或“逐键重排导致候选窗卡顿回跳”的问题。**TypeInput** 采用与 [VoiceInput](https://github.com/gura8390/VoiceInput) 姊妹呼应的工程思路，分两阶段重构：

### 1. 留壳砍肉（极简 Windows 底座）
- **保留并改造 `wind_tsf`（C++ TSF 外壳）**：沿用上游经过大量 Win10/11 宿主验证的 COM/TSF/AppContainer 兼容层，不重造 TSF 轮子；产品名、语言栏提示、关于信息与版本资源统一为 TypeInput。
- **大幅裁剪非核心生态**：移除 Linux / macOS / 移动端 / WASM 平台代码、云同步与局域网同步（`wind-sync` / `wind-lan` / `apps/sync`）、扩展程序宿主（`extension_host`）、五笔/笔画/码表方案及动画皮肤；移除上游自带的 n-gram 语法模型（`wanxiang-mini.gram` 及 `octagram/gramdb` 解析链）与联想“下一词表”模型（`data/assoc/assoc_bigram.txt`），不再携带任何 n-gram 语言模型；升级安装时会清理旧版本遗留的 `data/assoc` 与 `data/schemas/pinyin/grammar` 文件。
- **开箱极简配置**：默认采用 **小鹤双拼（`shuangpin`）+ 白霜拼音词库（`rime-frost`）+ 原生扁平无动效主题（`msime`）**，关闭强制内存锁定（`dict_cache_policy = "off"`），空闲 CPU 保持 **0%**。
- **便携隔离与防复活卸载**：支持目录内 `portable_mode` 便携模式（不污染 `%APPDATA%`）；卸载脚本先写入 `.ime_disabled` 守卫再注销 TSF 与停服，杜绝已注入旧宿主进程把后台服务重新拉起；登录自启动仅通过 Windows 启动文件夹快捷方式（`.lnk`）管理，不写注册表。
- **无悬浮窗设计**：精简版停用常驻悬浮工具栏，中英切换、标点、全半角、简繁转换、软键盘与设置入口统一收进右下角输入法图标的右键菜单；安装后自动把 TypeInput 置于中文输入法列表首位并设为默认输入法覆盖项。
- **内置轻量控制面板**：独立按需进程 `wind_panel.exe`，提供「常用设置」「词库管理」「关于」三个简体中文页签，通过本地命名管道 JSON-RPC 读写运行中服务，打开才占用资源，不增加输入法常驻内存。

### 2. 外置 Transformer 整句重排（纯 CPU、只重排既有候选、闲置释放）
- **提交态摘果子，不拦原始按键**：输入中途零干预，保持原汁原味的双拼手感；仅在整句按空格确认提交（`commit`）的出口，直接从引擎组合态读取标准全拼音节与 `sentence_pool`（Top-5 整句 N-best 池）。
- **推理彻底外置**：推理库绝不静态链接进输入法主服务，而是通过独立子进程 `wind_rerank_worker.exe`（stdin/stdout NDJSON）动态加载纯 CPU `llama.dll`（复用 `VoiceInput` 的 `b9090` ABI，强制纯 CPU 推理，绝不唤醒独显、不争抢显存）。
- **纯 Logprobs 重排**：对共享前文 `left_context`（最多 20 字；失焦、切换输入法、移动光标时立即清空，10 秒无新上屏也会过期）做前缀 KV-Cache 复用，逐条计算 Top-5 整句候选的平均每 token 条件对数概率并择优上屏——不做自回归生成，只在既有候选中重排，不增删或改写文字。
- **分流、预热与兜底**：
  - **短词直通**：连续音节 `< 6` 个直接跳过重排，不唤醒 worker；
  - **第 4 音节异步预热**：组合态输入到第 4 个音节时异步发送 `warmup` 拉起休眠中的 worker，藏掉冷启动耗时；`warmup_syllables=0` 可关闭预热；
  - **硬超时兜底**：提交等待上限 `300 ms`（可配置），超时或未装模型时直接使用原生首选 `candidates[0]`；
  - **闲置自动卸载**：默认停打长句 120 秒后 worker 自动释放模型并退出（后台每 10 秒检查一次，实际约 120–130 秒）；使用电池且闲置 30 秒或系统内存占用 ≥85% 时提前卸载，系统内存回落到服务自身水平。

---

## 二、本机实测性能与内存数据

2026-12-17 实测环境：Windows 11 家庭版中文版 10.0.26300 x64，Intel Core i9-14900HX（32 逻辑线程），15.7 GB 内存；仅使用 CPU（`ggml-cpu-alderlake.dll`，0 GPU），`Qwen2.5-0.5B-Instruct-Q4_K_M.gguf`，524,577 词条白霜拼音词库，版本 `0.137.0-beta.1-p2`。原始数据与方法见 [`docs/benchmarks/2026-12-17-windows-x64/summary.md`](docs/benchmarks/2026-12-17-windows-x64/summary.md)。

| 状态 / 进程 | 专用工作集（任务管理器内存） | 私有提交 | 耗时 / 说明 |
| --- | ---: | ---: | --- |
| **`wind_input.exe`**（空闲） | **14.21 MB** | **18.05 MB** | 空闲 30 秒 CPU **0%**；短词（<6 音节）直通，不唤醒 worker |
| **`wind_input.exe`**（长句负载后） | **19.07 MB** | **23.36 MB** | 峰值专用 19.07 MB |
| **`wind_rerank_worker.exe`**（长句热态） | **91.05 MB** | **173.87 MB** | 仅 CPU；默认闲置约 120–130 秒后退出，5 秒测试设置下轮询 8.66 秒内退出 |
| **热态合计** | **~110.1 MB** | **~197.2 MB** | 闲置卸载后仅主服务约 **19.1 MB** |
| **短词延迟**（`nihc ` → 你好，2000 次） | — | — | 服务端 p50 **3.10 ms**，p95 **5.98 ms**，p99 **6.89 ms**，max 10.40 ms；2000/2000 正确 |
| **重排直调（冷启动，含加载）** | — | — | p50 **373.05 ms**（3 次；真实打字由第 4 音节预热掩盖大部分冷启动） |
| **重排直调（热态 4 候选）** | — | — | p50 **100.23 ms**，p95 **119.74 ms**，p99 **136.96 ms**；300/300 正确 |
| **长句提交（6 音节 + 重排）** | — | — | p50 **184.84 ms**，p95 **212.73 ms**，p99 **227.24 ms**，max 233.77 ms；500/500 正确 |
| **`wind_panel.exe`**（常用设置页） | **75.04 MB** | **135.82 MB** | 按需进程，不打开不占内存 |

> 口径：短词/长句为 MCP `ime_test_input` 模拟按键的服务端处理耗时（不含 TSF 跨进程与宿主渲染），重排直调为 `ime_rerank_test`，CPU 为进程 `TotalProcessorTime` 增量。可通过 `pwsh -File scripts/benchmark.ps1 -OutDir docs/benchmarks/<日期>-windows-x64` 复测。
> 内存另有工作集口径：`wind_rerank_worker.exe` 热态工作集约 472 MB（模型文件映射页计入工作集，而专用工作集仍约 91 MB）；任务管理器按列显示的值会不同。

---

## 三、目录结构

```text
TypeInput/
├── wind_tsf/                      # 基于上游的 C++ TSF 外壳（Windows COM / AppContainer，TypeInput 品牌化）
├── wind_input/
│   ├── apps/service/              # 精简版主服务 wind_input.exe（含本地 MCP 与自启动管理）
│   ├── apps/panel/                # 轻量控制面板 wind_panel.exe（常用设置 / 词库管理 / 关于）
│   ├── apps/rerank_worker/        # 独立外置 Transformer 重排子进程 wind_rerank_worker.exe
│   └── crates/                    # 精简后的 Rust 核心引擎、协调器、桥接与渲染层
├── data/                          # 精简默认配置、小鹤双拼/全拼方案与原生 msime 主题
├── scripts/test_mcp_e2e.ps1       # 端到端 MCP 与重排自动化验收脚本
├── scripts/test_mcp_smoke.ps1     # CI 用无模型 MCP 冒烟测试
├── scripts/test_install_regression.ps1 # 安装/升级后的只读回归检查
├── scripts/benchmark.ps1          # 内存 / 延迟 / CPU 基准测试脚本（结果写入 docs/benchmarks/）
├── scripts/package-release.ps1    # 按 docs/VERSION 打包安装器 / 便携版 / 轻量包并生成 SHA256SUMS
├── scripts/fetch-model.ps1        # 按 SHA-256 按需下载整句重排模型
├── scripts/sign-release.ps1       # Authenticode 签名辅助（需要证书）
├── scripts/check-update.ps1       # 读取 GitHub Release 的 latest.json 检查更新
├── build.ps1                      # 一键拉取白霜词库、编译 TSF/Rust 并组装 dist/
├── LICENSE                        # GNU GPL v3
└── NOTICE.md                      # 第三方组件与词库许可声明
```

---

## 四、构建与运行

### 1. 环境要求
- Windows 10/11 x64
- Rust stable（`x86_64-pc-windows-msvc`）
- MSVC C++ Build Tools + CMake + Ninja + Windows SDK

### 2. 一键构建
```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Release -Installer
```
脚本会自动：
1. 从 `gaboolic/rime-frost` 拉取开源白霜拼音词库到 `data/schemas/pinyin/`（不入库）；
2. 用 CMake + Ninja 编译 `wind_tsf.dll`（x64）；
3. 编译 Release 版 `wind_input.exe`、`wind_rerank_worker.exe`、`wind_panel.exe` 与安装器 `TypeInputSetup.exe`，并组装 `dist/`（含 `licenses/`、`fetch-model.ps1`）。

其他入口：`-Check`（应用 cargo check）、`-Test`（`cargo test --workspace --lib`）、`-SkipTsf`（不重编 TSF）；CI 配置见 `.github/workflows/ci.yml`。发布步骤见 [docs/RELEASING.md](docs/RELEASING.md)，签名与更新链路见 [docs/SIGNING.md](docs/SIGNING.md)。

### 3. 准备外置重排运行库与模型（可选）
若未放置模型，输入法仍作为超轻量双拼输入法正常运行（短词直通）；轻量便携包默认不含模型。如需启用 Transformer 整句重排，在仓库根目录运行 `pwsh -File .\scripts\fetch-model.ps1`（自动下载到 `models/` 并按 SHA-256 校验），再重新运行 `build.ps1 -Release` 组装 `dist/`；已安装目录可运行 `pwsh -File scripts\fetch-model.ps1 -Destination 'C:\Program Files\TypeInput\models'`（需管理员权限）。也可以手动准备：
- `dist/runtime/llama/`：`llama.dll`、`ggml.dll`、`ggml-base.dll`、`libomp140.x86_64.dll` 及对应 CPU 后端（如 `ggml-cpu-alderlake.dll` / `ggml-cpu-haswell.dll` / `ggml-cpu-x64.dll`，兼容 `llama.cpp` b9090 ABI，可直接复用 `VoiceInput` 运行库）；
- `dist/models/qwen2.5-0.5b-instruct-q4_k_m.gguf`（可从 HuggingFace / `hf-mirror.com` 的 `Qwen/Qwen2.5-0.5B-Instruct-GGUF` 下载）。

### 4. 便携体验与卸载
- 进入 `dist/`，双击 **`注册并启动输入法.bat`**（确认 UAC 授权），按 `Win + Space` 切换到输入法即可使用。
- 退出并卸载时，双击 **`卸载并停止输入法.bat`** 即可注销 TSF、移除系统语言栏入口并安全停止全部进程。

---

## 五、本地 MCP 能力

主服务内置零 tokio 依赖的本地 **Streamable HTTP MCP** 服务（仅绑定 `127.0.0.1:17325/mcp`，可通过 `WIND_MCP_PORT` 覆盖或设为 `0` 关闭），支持外部代理与自动化验收脚本直接查询与控制：

**访问令牌（可选）**：设置环境变量 `WIND_MCP_TOKEN`，或在 `%LOCALAPPDATA%\WindInput\mcp_token`（便携版为 `<解压目录>\localdata\mcp_token`）写入令牌并重启服务后，`POST /mcp` 需带 `Authorization: Bearer <令牌>`；`GET /health` 保持开放。默认未启用令牌以兼容既有本地 MCP 客户端。
**危险操作保护**：`ime_shutdown`、`ime_dict_delete_word`、`ime_dict_clear_user_words` 必须显式传入 `confirm=true`，否则返回中文错误。写操作会以 info 级别记录工具名与成败（不记录参数和用户输入）。配置与调用示例见 [使用与MCP说明.md](使用与MCP说明.md)。

- `ime_get_status`：查询版本、方案、中英/全半角/标点/简繁、自启动、内存与 Transformer 重排统计
- `ime_set_mode`：切换中英、全半角、简繁、工具栏、活跃方案与双拼布局
- `ime_get_config` / `ime_set_config`：读写配置并持久化热重载
- `ime_set_autostart`：通过 Windows 启动文件夹 `.lnk` 开关登录自启动
- `ime_test_input`：模拟按键序列输入并返回组合串与上屏结果
- `ime_rerank_config` / `ime_rerank_test`：调整重排参数并直调外置 Worker 测试打分与耗时（`warmup_syllables=0` 关闭预热）
- `ime_dict_status` / `ime_dict_user_words` / `ime_dict_delete_word` / `ime_dict_clear_user_words` / `ime_dict_set_enabled`：词库概况与系统词库开关、用户词分页查询/删除/清空（删除与清空需 `confirm=true`）
- `ime_shutdown`：安全落盘并连带退出主服务与外置 Worker（需 `confirm=true`）

---

## 六、开源协议

本项目遵循上游的 **GNU General Public License v3.0 (GPL-3.0)** 协议发布，详见 [LICENSE](LICENSE) 与 [NOTICE.md](NOTICE.md)。

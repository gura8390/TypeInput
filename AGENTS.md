# AGENTS.md — TypeInput 协作约定

> TypeInput 是面向 Windows 10/11 的极简、低内存中文双拼输入法，基于开源项目
> 清风输入法（WindInput，作者 huanfeng，GPL-3.0）二次开发，属于非官方分支。
> 上游版权与许可证见 `LICENSE`、`NOTICE.md`；产品品牌约定见 `BRANDING.md`。

## 仓库地图

| 位置 | 内容 |
| --- | --- |
| `wind_input/` | Rust cargo workspace（`crates/*` 核心库 + `apps/` 四个可执行程序） |
| `wind_input/apps/service/` | 主服务 `wind_input.exe`（TSF 桥、MCP、自启动） |
| `wind_input/apps/panel/` | 控制面板 `wind_panel.exe`（常用设置 / 词库管理 / 关于，Rust + egui/glow） |
| `wind_input/apps/rerank_worker/` | 外置 Transformer 重排子进程 `wind_rerank_worker.exe` |
| `wind_input/apps/installer/` | 原生 Windows 安装/卸载程序 `TypeInputSetup.exe`（支持 `--silent --install/--uninstall`） |
| `wind_tsf/` | C++17 TSF DLL `wind_tsf.dll`（基于上游，产品名/图标/语言栏提示已 TypeInput 化） |
| `data/` | 默认 `config.toml`、小鹤双拼/全拼/英文方案、白霜词库与 `msime` 主题 |
| `scripts/` | MCP 冒烟/端到端、安装回归、基准、打包、模型下载、签名与更新检查脚本；部分上游脚本保留但不参与精简版构建 |
| `docs/` | `VERSION` 为版本唯一真源；`docs/README.md` 说明文档定位；上游历史设计资料归档在 `docs/archive/` |
| `dist/`、`release_assets/` | 构建/打包产物（不入库） |

### 精简范围（不要重新引入）

- 已移除 Linux / macOS / 移动端 / WASM / 云同步 / 扩展宿主 / 五笔与码表方案 / 动画皮肤。
- **n-gram 语言模型已全部移除**：不再有 `wanxiang-mini.gram`、`gramdb` / `octagram`、
  `schema.pinyin.grammar`、`mobile.grammar`、`sentence_grammar_weight`，也没有联想
  “下一词表” `data/assoc/assoc_bigram.txt` 及 `wind-assoc::bigram` / `input.association.bigram`。
  联想仅保留 History / Prefix / Punct 三源。不要再把模型文件、解析器、配置或脚本加回来。
- 悬浮工具栏已移除（`ui.toolbar.visible` 固定 `false`），原工具栏功能在右下角输入法图标的右键菜单；
  “词库管理… / 设置… / 关于 v…”打开 `wind_panel.exe` 的对应页签。
- 安装后 `zh-Hans-CN` 输入法列表首位与默认覆盖项指向本输入法；卸载/重装逻辑在安装器中。

### 品牌与命名约定

- 产品名统一为 **TypeInput**。面向用户的窗口标题、安装器、开始菜单/启动快捷方式、
  注册表卸载项、TSF 语言栏提示、MCP 服务名、主题作者、数据文件说明头和文档都使用 TypeInput。
- 仅在上游归属/许可证说明（README 致谢、NOTICE、LICENSE、BRANDING、关于页致谢）中保留
  “清风输入法 / WindInput”字样。
- 为兼容既有用户数据，内部目录名 `%APPDATA%\WindInput`、`%LOCALAPPDATA%\WindInput`、
  `Software\WindInput`、注册表 CLSID/profile GUID、管道名、crate 名、exe 名与 `wind_tsf.dll`
  等技术标识保持不变。
- 旧版自启动快捷方式 `清风输入法.lnk`、开始菜单旧文件夹与数据文件头
  `# 清风输入法 · ` 只作为升级迁移的 legacy 输入处理，新写入一律 TypeInput。
- 品牌资产：`assets/logo.png`、`assets/installer.ico`、`assets/typeinput-icon.png`、
  `wind_tsf/res/wind_input.ico`、`pic/logo.png`、面板 `assets/icon_64.rgba` 同源。
  当前图标由 Gemini 图片生成（深色键帽 T / 双 标志），不得再用上游“风”字图标。
- 面板不内嵌第三方商业字体，启动时读取系统 Microsoft YaHei / SimSun / SimHei 回退；
  不要把 `FZGWKaiS.ttf` 之类字体加回仓库或安装包。
- 面向用户界面一律简体中文；英文只用于产品名、技术标识与必要原文。

## 构建与测试

所有命令在仓库根目录执行；PowerShell 脚本是 UTF-8 无 BOM，**用 pwsh 7**
（`pwsh -NoProfile -File .\build.ps1 -Release`），不要用 Windows PowerShell 5.1。

- `pwsh -File .\build.ps1 -Release -Installer`：编译 TSF（CMake/Ninja）+ `wind_service` / `wind_rerank_worker` /
  `wind_panel` / `wind_installer`（release），组装 `dist/`（含 `data/`、`runtime/`、`models/`、`licenses/`、使用说明与 `fetch-model.ps1`）。
  脚本内部会加载本机 MSVC x64 与 Windows SDK 环境；需要 `C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat`
  或等价 VS Build Tools，以及本地 Windows SDK（路径见脚本）。只停止从 `dist/` 运行的实例，
  不误杀 `C:\Program Files\TypeInput` 的已安装服务。
- `pwsh -File .\build.ps1 -Check`：对 `wind_service`、`wind_rerank_worker`、`wind_panel` 做 cargo check。
- `pwsh -File .\build.ps1 -Test`：`cargo test --workspace --lib`（使用同一套 MSVC/SDK 环境）。
- **TSF 头文件依赖**：`build.ps1` 会探测 `cl /showIncludes` 的真实前缀，并修正 CMake 在 UTF-8
  代码页下生成的 `msvc_deps_prefix`；不要绕过 `build.ps1` 直接跑 Ninja，否则中文环境可能丢失头文件依赖、
  改了 `Globals.h` 却不重编 `Register.cpp`（历史上曾导致 TSF 注册名滞后）。
- 全量检查（含所有 crate 与测试目标，需先具备 MSVC/SDK 环境）：
  `cargo check --workspace --all-targets`（在 `wind_input/` 下）。
- MCP 端到端：`pwsh -File .\scripts\test_mcp_e2e.ps1`，它用 `dist/` 启动隔离的便携实例，
  端口 `17329`，覆盖 14 个 MCP 工具、工具栏移除、词库读写、短词直通、重排和优雅退出。
  运行前请先完成 `build.ps1 -Release`（否则 `dist/` 是旧二进制）。
- 性能基准：`pwsh -File .\scripts\benchmark.ps1 -OutDir docs\benchmarks\<日期>-windows-x64`。
  默认连接 `127.0.0.1:17325` 的已安装服务，采集空闲/短词/长句/重排延迟、内存与 CPU；
  会临时把 `idle_unload_secs` 改为 5 秒并在结束时恢复。基准期间避免其他重负载与同时打字。
- 安装/更新本机：安装器支持 `TypeInputSetup.exe --silent --install [--dir ...] [--no-autostart] [--no-launch]`
  与 `--silent --uninstall [--purge-user-data]`，需要管理员令牌（UAC）。
  不要直接运行 `wind_input\target\release\TypeInputSetup.exe` 做安装（同级没有 `payload/`，且会命中
  Cargo 构建目录保护）；请用 `release_assets\TypeInput-v<版本>-Windows-x64-Installer\` 里的安装器，
  或解压 `Installer.zip` 后再运行。
- MCP 默认端点 `http://127.0.0.1:17325/mcp`（`GET /health`），仅绑定 `127.0.0.1`；
  环境变量 `WIND_MCP_PORT` 可改端口或设为 `0` 关闭。
- MCP 可选访问令牌：环境变量 `WIND_MCP_TOKEN` 或 `%LOCALAPPDATA%\WindInput\mcp_token`
  （便携版 `localdata/mcp_token`）；`ime_shutdown`、`ime_dict_delete_word`、`ime_dict_clear_user_words`
  必须传 `confirm=true`。写操作审计日志只记录工具名与成败。
- 发布与签名：`docs/RELEASING.md`、`docs/SIGNING.md`；CI 在 `.github/workflows/ci.yml`。

### 测试注意

- `build.ps1 -Test`（`cargo test --workspace --lib`）应保持全绿。精简分支已移除依赖
  已裁剪数据（笔画方案、五笔码表、首右形码表等）的测试，并把代码默认值与 `data/config.toml`
  对齐（默认小鹤双拼、`schema.dict_cache_policy = "off"`）；新增测试需要数据时用合成夹具，
  不要依赖上游旧默认值。
- 测试里的文本比较先统一换行（`\r\n` → `\n`），不要假设工作区是 LF；移动端派生目录迁移仅在
  Unix 上运行（`state_relocate` 与对应协调器测试按平台门控），避免 Windows 锁语义造成误报。
- 修改 Rust 后必须运行 `cargo fmt`（workspace）并把纯格式改动与逻辑改动分开提交。
- 候选/引擎/协调器相关改动至少运行对应 crate 的相关单测与 `scripts/test_mcp_e2e.ps1`。

## 提交纪律（多会话共仓）

- 提交只用**显式路径** `git add <文件...>`，禁止 `git add -A` / `git add .`，避免卷入其他会话的改动。
- 提交信息用常规工程风格 `type(scope): 摘要` + 中文正文；不要添加 `Co-Authored-By`、
  `Generated with`、`Constraint:`、`Confidence:`、`Tested:` 等 AI 附加 trailer。
- 提交信息、注释与文档不要带个人信息（真实姓名、邮箱、内网地址/主机名、含用户名的本机路径）。
- 逻辑修改与纯 `cargo fmt` 修改分开提交。
- 版本号唯一真源是 `docs/VERSION`。单次改动用补丁后缀累计（`…-p1` → `…-p2`）；
  升级正式版本号需用户明确批准。不要手改各 `Cargo.toml` 的 `version`。
- 推送远端：`origin` = `https://github.com/gura8390/TypeInput.git`（先 `git status` 确认自己的改动集）。

## 代码与文档约定

- 注释写结论与不变量，不写排查过程/时间线/实测数据；用词用“默认”，不写“出厂”。
- 新测试放独立 `*_tests.rs`（同目录）或并入 `tests/it/`；不要往源码里塞长 `mod tests`。
- 日志级别：`info` 仅记录生命周期事件，绝不包含用户输入、候选词与词库内容；详细数据走 `debug`/`trace`。
- Rust 跨 crate 的 `Config` / `Schema` (反)序列化走 `wind-config` 非泛型入口。
- 输入流程禁止读盘；自带数据文件一律经覆盖解析函数定位（`Config::resolve_data_file` 等）。
- 中文界面文案必须与实现一致；删改功能时同步清理配置默认值、`data/config.toml`、`config_schema`、
  MCP 工具说明、面板、安装器、文档与 `NOTICE.md`。
- 不引入外部闭源工具/商业字体/未署名数据；数据与模型文件的许可证记录在 `NOTICE.md`，
  移除组件时同步删除对应条目。
- 性能报告：写入 `docs/benchmarks/<日期>-windows-x64/`（`summary.md`、`summary.json` 与 CSV 原始数据），
  在 `README.md` 中引用并注明测试方法与限制。

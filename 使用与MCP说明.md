# TypeInput 使用与 MCP 接入说明

## 1. 架构与特性

TypeInput 是基于开源项目 [清风输入法（WindInput）](https://github.com/huanfeng/WindInput) 完成“留壳砍肉 + 外置 Transformer 整句重排”两阶段改造的 Windows 10/11 中文输入法。本项目是清风输入法（WindInput）的非官方分支，与原项目及其作者无关。

- **TSF 外壳**：使用 `wind_tsf.dll`（C++ TSF COM/AppContainer 兼容层），产品名、语言栏提示、图标与版本资源已统一为 TypeInput；
- **极简低内存底座**：移除跨平台、云同步、扩展宿主、五笔/码表与动画皮肤，并移除上游 n-gram 语法模型与联想下一词表；默认 **小鹤双拼 + 白霜拼音词库 + 原生 `msime` 主题**，主服务专用内存实测约 **12–18 MB**（空闲 12.32 MB / 长句负载后 17.33 MB），空闲 CPU **0%**；
- **外置 Transformer 整句重排（纯 CPU、只重排既有候选）**：
  - 独立子进程 `wind_rerank_worker.exe` 动态加载纯 CPU `runtime/llama/llama.dll`（复用 VoiceInput b9090 ABI，不占用独显/显存），加载 `models/qwen2.5-0.5b-instruct-q4_k_m.gguf`；
  - **短词直通**：连续音节 < 6 个直接走词库上屏，不唤醒 worker（2000 次实测服务端 p50 9.1 ms）；
  - **第 4 音节异步预热**：组合态达到第 4 音节时异步发 `warmup` 拉起 worker，藏掉冷启动延迟；`warmup_syllables=0` 关闭预热；
  - **提交态纯 Logprobs 重排**：整句按空格确认时，从底座 `sentence_pool` 提取 Top-5 整句候选计算条件对数概率择优上屏（不做自回归生成，只在既有候选中重排，不增删或改写文字），硬超时 300ms 兜底使用原生首选；
  - **上下文清理**：前文 `left_context` 最多保留 20 字，10 秒无新上屏自动清空；失焦、切换输入法、用户移动光标时立即清空；
  - **闲置自动卸载**：默认停打长句 120 秒后 worker 自动退出释放模型内存（后台每 10 秒检查一次，实际约 120–130 秒；热态约 91 MB → 退出后 0 MB）；使用电池且闲置 30 秒或系统内存占用 ≥85% 时提前卸载；
- **便携隔离与防复活卸载**：目录内含 `portable_mode` 标记不污染 `%APPDATA%`；卸载脚本会先写 `.ime_disabled` 标记再注销 TSF 与停服，杜绝已注入旧宿主把后台进程重新拉起；
- **无悬浮窗 + 轻量控制面板**：停用常驻悬浮工具栏，中英切换、标点、全半角、简繁转换、软键盘与设置入口统一收进右下角输入法图标的右键菜单；「词库管理…」「设置…」「关于版本号」打开同目录 `wind_panel.exe` 的对应页签；安装时自动将 TypeInput 置于中文输入法列表首位并设为默认输入法覆盖项。

## 2. 使用方式

1. **标准安装版**：解压后运行 `TypeInputSetup.exe`，按向导安装到 `C:\Program Files\TypeInput`（支持自定义路径）；安装完成后按 `Win + Space` 切换到 **TypeInput**。卸载可在 Windows「设置 → 应用」或安装目录的 `Uninstall.exe` 中执行。
2. **便携版**：双击 [注册并启动输入法.bat](注册并启动输入法.bat)（确认 UAC 授权），随后按 `Win + Space` 切换到 **TypeInput** 即可体验；双击 [卸载并停止输入法.bat](卸载并停止输入法.bat) 即可注销 TSF、移除系统语言栏入口并安全停止所有进程。
3. **按需启用整句重排**：轻量包不含模型。在应用目录运行 `pwsh -File .\fetch-model.ps1`（仓库根目录运行会自动放入 `models/` 并供 `build.ps1` 组装；已安装目录需用管理员 PowerShell，并把 `-Destination` 指向安装目录的 `models`）。脚本按 SHA-256 校验 491 MB 的 Qwen2.5-0.5B-Instruct Q4_K_M 模型；`runtime/llama/` 已随轻量包提供。重排模型与 CPU 运行库的许可证副本位于 `licenses/`。

## 3. 本地 MCP 接入说明

- **传输协议**：Streamable HTTP（JSON-RPC 2.0），仅绑定 `127.0.0.1`
- **默认端点**：`http://127.0.0.1:17325/mcp`（健康探针 `GET http://127.0.0.1:17325/health`）
- **自定义端口**：环境变量 `WIND_MCP_PORT=<端口>`（设为 `0` 禁用）
- **访问令牌（可选）**：设置环境变量 `WIND_MCP_TOKEN`，或在 `%LOCALAPPDATA%\WindInput\mcp_token`（便携版为 `<解压目录>\localdata\mcp_token`）写入令牌后重启服务；之后 `POST /mcp` 需要 `Authorization: Bearer <令牌>`，健康探针保持开放。
- **危险操作保护**：`ime_shutdown`、`ime_dict_delete_word`、`ime_dict_clear_user_words` 需显式传 `confirm=true`，否则返回中文错误；写操作以 info 级别记录工具名与成败（不记录参数或用户输入）。

### 已暴露工具清单（14 项）

| 工具名 | 说明 |
| --- | --- |
| `ime_get_status` | 查询版本、活跃方案、双拼布局、中英/全半角/标点/简繁、自启动、内存与 Transformer 重排状态 |
| `ime_set_mode` | 切换中英、全半角、简繁、工具栏、活跃方案与双拼布局 |
| `ime_get_config` | 读取配置项或核心配置摘要 |
| `ime_set_config` | 修改配置项并持久化到 `config.toml`，同步热重载 |
| `ime_set_autostart` | 通过 Windows 启动文件夹 `.lnk` 开启/关闭登录自启动（不写注册表） |
| `ime_test_input` | 向协调器发送模拟按键序列，返回组合串、动作轨迹与上屏文本 |
| `ime_rerank_config` | 查询或调整外置 Transformer 重排开关、最小音节数、预热阈值、超时毫秒与闲置卸载秒数 |
| `ime_rerank_test` | 直调外置 Transformer worker 对给定候选句进行 Logprobs 打分重排并返还得分与耗时 |
| `ime_dict_status` | 查询当前/指定方案的词库概况、用户词数、临时词数与系统词库启用列表 |
| `ime_dict_user_words` | 分页查询/搜索用户词库 |
| `ime_dict_delete_word` | 删除一条用户词（需 `confirm=true`） |
| `ime_dict_clear_user_words` | 清空指定方案的全部用户词（不可撤销，需 `confirm=true`） |
| `ime_dict_set_enabled` | 启用或停用指定方案的可开关系统词库 |
| `ime_shutdown` | 安全落盘用户数据并优雅退出主服务与外置 worker（需 `confirm=true`） |

# TypeInput（精简 + Transformer 重排）使用与 MCP 接入说明

## 1. 架构与特性
**TypeInput** 是基于开源项目 [清风输入法（WindInput）](https://github.com/huanfeng/WindInput) 完成“留壳砍肉 + 外置 Transformer 整句重排”两阶段改造的 Windows 10/11 中文输入法。本项目是清风输入法（WindInput）的非官方分支，与原项目及其作者无关。

- **保留并改造 TSF 外壳**：使用 `wind_tsf.dll`（C++ TSF COM/AppContainer 兼容层），并按 TypeInput 名称重新编译；
- **极简低内存底座**：移除跨平台、云同步、扩展宿主、五笔/码表与动画皮肤，同时移除上游自带的 n-gram 语法模型与联想下一词表；默认 **小鹤双拼 + 白霜拼音词库 + 原生 `msime` 主题**，主服务专用内存实测约 **12–18 MB**（空闲 12.32 MB / 长句负载后 17.33 MB），空闲 CPU **0%**；
- **外置 Transformer 整句重排（纯 CPU、只重排既有候选）**：
  - 独立子进程 `wind_rerank_worker.exe` 动态加载纯 CPU `runtime/llama/llama.dll`（复用 VoiceInput b9090 ABI，不占用独显/显存），加载 `models/qwen2.5-0.5b-instruct-q4_k_m.gguf`；
  - **短词直通**：连续音节 < 6 个直接走词库上屏，不唤醒 worker（2000 次实测服务端 p50 9.1 ms）；
  - **第 4 音节异步预热**：组合态达到第 4 音节时异步发 `warmup` 拉起 worker，藏掉冷启动延迟；
  - **提交态纯 Logprobs 重排**：整句按空格确认时，从底座 `sentence_pool` 提取 Top-5 整句候选计算条件对数概率择优上屏（不做自回归生成，只在既有候选中重排，不增删或改写文字），硬超时 300ms 兜底使用原生首选；
  - **闲置自动卸载**：默认停打长句 120 秒后 worker 自动退出释放模型内存（后台每 10 秒检查一次，实际约 120–130 秒；热态约 91 MB → 退出后 0 MB）；
- **便携隔离与防复活卸载**：目录内含 `portable_mode` 标记不污染 `%APPDATA%`；卸载脚本会先写 `.ime_disabled` 标记再注销 TSF 与停服，杜绝已注入旧宿主把后台进程重新拉起。
- **轻量包与按需模型**：`Lite-NoModel` 便携包不包含 491 MB 模型，保留 `runtime/llama/`；需要整句重排时在解压目录运行 `pwsh -File .\fetch-model.ps1`，按 SHA-256 校验后写入 `models/` 并重启服务。轻量包不含模型也可以正常打字与使用 MCP。
- **MCP 安全**：可选设置 `WIND_MCP_TOKEN` 或 `localdata\mcp_token` 后，`POST /mcp` 需 `Authorization: Bearer <令牌>`；`ime_shutdown`、`ime_dict_delete_word`、`ime_dict_clear_user_words` 需传 `confirm=true`。健康探针保持开放。
- **无悬浮窗 + 轻量控制面板**：停用常驻悬浮工具栏，原功能全部收进右下角输入法图标的右键菜单；「词库管理…」「设置…」「关于版本号」打开同目录 `wind_panel.exe` 的对应页签，安装时自动将 TypeInput 设为中文输入法列表第一项。

## 2. 使用方式
1. **注册并启动**：双击 [注册并启动输入法.bat](注册并启动输入法.bat)（确认 UAC 授权），随后按 `Win + Space` 切换到 **TypeInput** 即可体验。
2. **停止并卸载**：双击 [卸载并停止输入法.bat](卸载并停止输入法.bat) 即可注销 TSF、移除系统语言栏入口并安全停止所有进程。

## 3. 本地 MCP 接入说明
- **传输协议**：Streamable HTTP（JSON-RPC 2.0），仅绑定 `127.0.0.1`
- **默认端点**：`http://127.0.0.1:17325/mcp`（健康探针 `GET http://127.0.0.1:17325/health`）
- **自定义端口**：环境变量 `WIND_MCP_PORT=<端口>`（设为 `0` 禁用）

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
| `ime_dict_delete_word` | 删除一条用户词 |
| `ime_dict_clear_user_words` | 清空指定方案的全部用户词（不可撤销） |
| `ime_dict_set_enabled` | 启用或停用指定方案的可开关系统词库 |
| `ime_shutdown` | 安全落盘用户数据并优雅退出主服务与外置 worker |

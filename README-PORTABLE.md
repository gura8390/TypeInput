# 清风输入法（精简 + Transformer 重排便携版）使用与 MCP 接入说明

## 1. 架构与特性
本版本基于开源清风输入法（WindInput）完成“留壳砍肉 + 外置 Transformer 整句重排”两阶段改造，专为 Windows 10/11 打造：
- **冻结 TSF 外壳**：完整保留上游 `wind_tsf.dll`（C++ TSF COM/AppContainer 兼容层）；
- **极简低内存底座**：移除跨平台、云同步、扩展宿主、五笔/码表与动画皮肤；默认 **小鹤双拼 + 白霜拼音词库 + 原生 `msime` 主题**，主服务常驻专用内存仅约 **11.5–20 MB**，空闲 CPU **0%**；
- **外置 Transformer 整句重排（纯 CPU、零幻觉）**：
  - 独立子进程 `wind_rerank_worker.exe` 动态加载纯 CPU `runtime/llama/llama.dll`（复用 VoiceInput b9090 ABI，不占用独显/显存），加载 `models/qwen2.5-0.5b-instruct-q4_k_m.gguf`；
  - **短词 0ms 直通**：连续音节 < 6 个直接走词库上屏，不唤醒 worker；
  - **第 4 音节异步预热**：组合态达到第 4 音节时异步发 `warmup` 拉起 worker，藏掉冷启动延迟；
  - **提交态纯 Logprobs 重排**：整句按空格确认时，从底座 `sentence_pool` 提取 Top-5 整句候选计算条件对数概率择优上屏（零自回归生成、绝不乱改原意或增减字数），硬超时 300ms 兜底直通首选；
  - **120 秒闲置自动卸载**：停打长句 120 秒后 worker 自动退出释放全部模型内存（热态约 90 MB → 闲置 0 MB）；
- **便携隔离与防复活卸载**：目录内含 `portable_mode` 标记不污染 `%APPDATA%`；卸载脚本会先写 `.ime_disabled` 标记再注销 TSF 与停服，杜绝已注入旧宿主把后台进程重新拉起。

## 2. 使用方式
1. **注册并启动**：双击 [注册并启动输入法.bat](注册并启动输入法.bat)（确认 UAC 授权），随后按 `Win + Space` 切换到 **清风输入法** 即可体验。
2. **停止并卸载**：双击 [卸载并停止输入法.bat](卸载并停止输入法.bat) 即可注销 TSF、移除系统语言栏入口并安全停止所有进程。

## 3. 本地 MCP 接入说明
- **传输协议**：Streamable HTTP（JSON-RPC 2.0），仅绑定 `127.0.0.1`
- **默认端点**：`http://127.0.0.1:17325/mcp`（健康探针 `GET http://127.0.0.1:17325/health`）
- **自定义端口**：环境变量 `WIND_MCP_PORT=<端口>`（设为 `0` 禁用）

### 已暴露工具清单（9 项）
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
| `ime_shutdown` | 安全落盘用户数据并优雅退出主服务与外置 worker |

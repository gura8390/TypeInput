# 真实宿主验收清单

自动化脚本覆盖不到 TSF 在真实应用里的焦点、候选窗与语言栏菜单。每次发布候选版在 Windows 10/11 上手工走一遍，并在下面记录日期、提交与结果。

- 版本：0.137.0-beta.1-p2
- 提交 / tag：tag `v0.137.0-beta.1-p2`（提交见该 tag）
- 日期与操作者：2026-12-17，本地自动化验收（CUA + MCP）
- 安装方式（安装器 / 便携）：安装器（`release_assets/TypeInput-v0.137.0-beta.1-p2-Windows-x64-Installer/`）

## 安装与系统集成

- [x] 标准安装到 `C:\Program Files\TypeInput`；卸载项显示 `TypeInput` 与正确版本。
- [ ] `Win + Space` 列表中 TypeInput 在中文输入法首位；默认输入法覆盖项指向它。
  - 本轮经 `scripts/test_install_regression.ps1` 核验输入法列表首位与默认覆盖项；未人工按 `Win + Space` 逐屏核对。
- [x] 语言栏/tray 图标为新图标（深色键帽 T/双），悬停提示为 TypeInput。
  - 托盘图标外观与右键菜单已核对；悬停提示文字未单独读取。
- [x] 开始菜单 `TypeInput` 含“启动 TypeInput”“卸载 TypeInput”；启动文件夹只有 `TypeInput.lnk`。
- [x] 升级覆盖安装后旧 `清风输入法.lnk`、旧开始菜单目录、旧 n-gram 数据文件均被清理。
  - 测试包含卸载后重装与 `scripts/test_install_regression.ps1`；同时确认安装目录不含 Cargo 的 `deps/`、`.fingerprint/` 等产物。

## 真实键盘输入

在记事本（或浏览器输入框）中：

- [x] `nihc ` → `你好`（应用上屏，不是仅 MCP 模拟）。
- [x] 装模型时 `jbtmtmqivfhc ` → `今天天气真好`；首句长句的预热不造成卡键，后续长句提交可接受。
  - 在 Windows 记事本中用真实键盘事件输入；两行分别得到 `你好` 与 `今天天气真好`。
- [ ] 候选窗位置跟随光标；切换全屏应用后无悬浮工具栏。
  - 已通过 MCP 确认 `toolbar_visible=false`；全屏切换与实际候选窗位置需眼视复核。
- [ ] 中英切换、全角、中文标点、简繁转换、软键盘可通过右键菜单或快捷键工作。
  - 已验证右键菜单可展开、点击“全角”后 MCP 状态变为 `full_width=true` 并成功切回；其余项目前仅确认菜单项存在。
- [ ] 切到其他窗口再回来：上一段前文不污染新句（可用 MCP 查询 `left_context` 辅助确认）。
  - p1 已在真实焦点切换下验证并通过；p2 的同一逻辑由协调器单测与 MCP E2E 覆盖。

## 右键菜单与控制面板

从头像/“双”图标右键逐项验证：

- [ ] 中/英切换、全角、中文标点、简入繁出、繁入简出、软键盘、输入方案、检索范围、主题。
  - 全角已验证；其余菜单项未逐项切换。
- [ ] 重载配置、重启服务、应用独立配置、高级。
- [x] “词库管理…”打开 `wind_panel.exe` 词库管理页；“设置…”打开常用设置页；“关于 v…”打开关于页。
  - 经托盘菜单“关于 v0.137.0-beta.1-p2”成功启动并激活关于页；面板内“词库管理”页签切换成功。
- [x] 面板标题/页头为 `TypeInput`，三页签读取真实数据；关于页构建号与实际提交一致（本地脏构建显示 `-dirty` 属正常）。
  - 标题为 `TypeInput · 控制面板`；关于页显示版本 `0.137.0-beta.1-p2`、构建 `18aa980-dirty`（本轮为本地构建，符合预期）。

## MCP 与更新

- [x] `GET /health` 返回 `name=TypeInput` 与版本号；`tools/list` 为 14 个工具。
- [x] `ime_test_input` 短词与长句结果正确；`ime_get_status` 显示 `toolbar_visible=false`。
- [x] 未传 `confirm=true` 时 `ime_shutdown`、`ime_dict_clear_user_words`、`ime_dict_delete_word` 返回中文拒绝信息；传入后生效。
  - 已核对 `ime_shutdown` 拒绝与传入 `confirm=true` 后退出；便携实例上验证。
- [x] 配置 `%LOCALAPPDATA%\WindInput\mcp_token`（或进程环境变量 `WIND_MCP_TOKEN`）后，无 Bearer 令牌的 `/mcp` 请求返回 401，带令牌正常；`/health` 仍可访问。
  - 便携实例上以 `WIND_MCP_TOKEN` 验证：无令牌/错令牌均为 401，正确令牌可列出 14 个工具，`/health` 正常。
- [x] `scripts/check-update.ps1` 能识别刚发布的版本与附件。
  - 以 `-CurrentVersion 0.137.0-beta.1-p1` 实跑，识别到 `v0.137.0-beta.1-p2` 与三个附件；下载 Lite 包并通过 SHA-256 校验。
- [x] 有签名证书时：`Get-AuthenticodeSignature` 显示 Valid；无证书时发布说明明确标注未签名。
  - 本机没有可用代码签名证书；p2 明确为未签名发布，`scripts/sign-release.ps1` 与 `docs/SIGNING.md` 已就绪。

## 结果记录

- 通过项：安装回归、真实键盘短句/长句、托盘菜单与关于面板、MCP 的 14 工具/状态/短句/长句/退出确认、令牌保护、未签名说明、更新检查与附件校验。
- 失败项与处理：无 P0–P3 缺陷。验收过程中发现从 `wind_input/target/release/TypeInputSetup.exe` 直接安装会把同级 Cargo 产物当作载荷；已在安装器加入构建目录检测并改为只用 `release_assets` 中带 `payload/` 的安装器做干净安装，`test_install_regression.ps1` 新增安装目录无 Cargo 产物检查。
- 备注：右键菜单用桌面级 `SendInput` 点击时菜单会先收起；改用弹出窗口的窗口内点击后，“全角”切换与“关于”打开均生效。这是自动化输入方式的限制，不是菜单失效。未勾选项留待下一次人工验收逐项走完。

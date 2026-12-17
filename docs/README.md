# TypeInput 文档

TypeInput 是面向 Windows 10/11 的极简、低内存双拼输入法。本项目基于开源项目
[清风输入法（WindInput）](https://github.com/huanfeng/WindInput) 二次开发，属于
**非官方分支**，与原项目及其作者无关；上游版权与许可证见仓库根目录的
[LICENSE](../LICENSE)、[NOTICE.md](../NOTICE.md) 与 [BRANDING.md](../BRANDING.md)。

## 当前有效文档

| 文档 | 内容 |
| --- | --- |
| [README.md](../README.md) | 产品特性、构建方式、MCP 工具清单 |
| [README-PORTABLE.md](../README-PORTABLE.md) | 便携版使用与 MCP 接入说明 |
| [使用与MCP说明.md](../使用与MCP说明.md) | 使用说明与 MCP 接入文档（构建时复制到 `dist/` 并随安装包分发） |
| [VERSION](./VERSION) | 产品版本唯一真源（构建脚本与安装包读取） |
| `benchmarks/` | 性能基准脚本与实测数据（内存、延迟、CPU） |
| [RELEASING.md](./RELEASING.md) | 发布、打包、tag 与 GitHub Release 流程 |
| [SIGNING.md](./SIGNING.md) | 代码签名流程、当前未签名状态与更新检查链路 |
| [acceptance/real-host-checklist.md](./acceptance/real-host-checklist.md) | 真实宿主安装、键盘输入、右键菜单与 MCP 验收清单 |
| [archive/](./archive/README.md) | 上游历史设计/架构/重构资料归档说明 |

## 上游设计资料的定位

`docs/archive/` 下的 `architecture/`、`design/`、`redesign/` 与早先归档材料保留了
上游 WindInput 的历史设计与调研记录，便于追溯内核算法、TSF 兼容性与配置约定。它们
**不是当前精简产品的功能清单**：平台支持、云同步、移动端、五笔/码表、主题编辑器等
上游功能已在本分支裁剪，文中提到的配置文件、脚本与测试也可能已不存在。

本分支已明确移除上游的 n-gram 语言模型（`wanxiang-mini.gram`、octagram/gramdb
解析链、`schema.pinyin.grammar` / `mobile.grammar`）以及联想“下一词表”
（`data/assoc/assoc_bigram.txt` 与 `wind-assoc::bigram`）；相关文档中的重要偏离已在
对应章节开头以“TypeInput 说明”标注。

产品名称、安装界面、托盘与语言栏提示、MCP 服务名与默认快捷键名已统一为
**TypeInput**；数据目录仍沿用 `%APPDATA%\WindInput`、`%LOCALAPPDATA%\WindInput`
以兼容既有用户数据，属于内部标识，不会出现在产品界面中。

# assets —— TypeInput 品牌资产

本目录保存 TypeInput 自己的品牌图标（深色键帽：白色 T、冰青色斜线与「双」字，表达中英双输入），由产品仓独立维护：

| 文件 | 用途 | 规格 |
| --- | --- | --- |
| `logo.png` | 安装/卸载向导与项目展示使用的图标 | 144×144，圆角已烘焙在透明画布中 |
| `installer.ico` | 安装程序 / 卸载程序的 PE 图标 | 多尺寸，16→256 |
| `typeinput-icon.png` | 图标主位图（1024×1024） | Gemini 生成并裁切，各尺寸由它派生 |
| `typeinput-icon.svg` | 可编辑矢量参考稿 | 同造型的 SVG 复刻，便于改色/缩放；位图主文件仍是 PNG |

## 维护约定

- `installer.ico` 与 `wind_tsf/res/wind_input.ico`、`pic/logo.png` 使用同一套 TypeInput 图标；
  更换品牌图时这几处要同步。
- 面板窗口使用的 64×64 原始 RGBA 图标在 `wind_input/apps/panel/assets/icon_64.rgba`，
  由同一套图标生成。
- 重新生成各尺寸资产：安装 Pillow 后运行 `python scripts/build-icon-assets.py`（可用
  `--source` 指定新的主 PNG）。`typeinput-icon.svg` 只作矢量参考，不参与脚本的位图裁切生成。
- 不要再使用上游清风输入法的「风」字图标或第三方商业字体作为产品资产。

# 发布流程

TypeInput 的版本号唯一真源是 `docs/VERSION`。单次改动使用补丁后缀累计（例如 `0.137.0-beta.1-p1` → `p2`）；升级正式版本号需要用户明确批准。

## 发布前

1. 修改 `docs/VERSION` 并同步更新 `README.md`、`使用与MCP说明.md`、`README-PORTABLE.md` 与发布说明中的版本相关文字和实测数据。
2. 在工作区跑通：
   - `pwsh -File .\build.ps1 -Release -Installer`
   - `pwsh -File .\build.ps1 -Test`
   - `pwsh -File .\scripts\test_mcp_smoke.ps1`
   - 有模型时：`pwsh -File .\scripts\test_mcp_e2e.ps1` 与 `.\scripts\benchmark.ps1`
   - 安装后：`pwsh -File .\scripts\test_install_regression.ps1`
   - 本机安装/回归请运行 `release_assets\TypeInput-v<版本>-Windows-x64-Installer\TypeInputSetup.exe`
     （同级必须有 `payload/`）；不要直接运行 `target\release\TypeInputSetup.exe`，否则会把 Cargo
     构建目录当成安装载荷。
3. 确认 `git status` 干净（构建产物 `dist/`、`release_assets/` 已被忽略），提交并推送 `main`。
4. 需要签名时，先按 [SIGNING.md](SIGNING.md) 签名**再**打包。未签名发布必须在发布说明中写明。
5. 打包：`pwsh -File .\scripts\package-release.ps1`。它会生成：
   - `release_assets/TypeInput-v<版本>-Windows-x64-Installer.zip`
   - `release_assets/TypeInput-v<版本>-Windows-x64-Portable.zip`
   - `release_assets/TypeInput-v<版本>-Windows-x64-Lite-NoModel.zip`
   - `release_assets/SHA256SUMS.txt`、`latest.json`
   - 根目录 `TypeInput-Transformer便携版.zip` 与 `TypeInput-精简便携版.zip`
6. 根据新包的字节数与 SHA-256 更新 `release_assets/RELEASE_NOTES.md`（发布说明不随仓库提交，但作为 Release 附件上传）。

## 打 tag 与发布

```powershell
$ver = (Get-Content .\docs\VERSION -Raw).Trim()
git tag -a "v$ver" -m "TypeInput v$ver"
git push origin "v$ver"
gh release create "v$ver" `
  ".\release_assets\TypeInput-v$ver-Windows-x64-Lite-NoModel.zip" `
  ".\release_assets\TypeInput-v$ver-Windows-x64-Portable.zip" `
  ".\release_assets\TypeInput-v$ver-Windows-x64-Installer.zip" `
  ".\release_assets\SHA256SUMS.txt" ".\release_assets\latest.json" `
  ".\release_assets\RELEASE_NOTES.md" `
  --title "TypeInput v$ver" --notes-file ".\release_assets\RELEASE_NOTES.md"
```

GitHub CLI 需要 `repo` 权限；在包含 `.github/workflows/` 改动时，推送 token 还需要 `workflow` 权限。没有该权限时先由仓库所有者执行 `gh auth refresh -s workflow`。`gh` 未登录时不要尝试绕过，改用网页 Release 页面手工上传同名附件。

## 发布后

- 用 `pwsh -File .\scripts\check-update.ps1 -CurrentVersion <旧版本>` 验证 `latest.json` 可被发现、版本比较与附件哈希正确。
- 以真实宿主验收清单（`docs/acceptance/real-host-checklist.md`）做一轮安装、键盘输入、右键菜单与 MCP 检查。
- 不再修改已发布 tag 指向的提交；修复问题发布新的补丁后缀版本。

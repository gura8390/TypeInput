# 代码签名与更新检查

## 当前状态

TypeInput `0.137.0-beta.1-p2` 的发布产物未做 Authenticode 签名：当前构建环境与仓库中没有可用的代码签名证书。未签名 exe/安装器可能触发 Windows SmartScreen 警告；请以 GitHub Release 的 SHA-256 清单核对下载内容，并在本地用杀毒软件扫描。**不要用自签名证书冒充受信任发布**。

## 签名流程

1. 取得受信任的代码签名证书（OV/EV 代码签名或 Azure Trusted Signing 等），安装到当前用户/机器的证书存储，或准备 PFX。
2. 先完成构建：

   ```powershell
   pwsh -File .\build.ps1 -Release -Installer
   ```

3. 对以下文件签名：
   - `dist\wind_tsf.dll`（TSF 外壳，安装时会复制到 `System32\IME\TypeInput`）
   - `dist\wind_input.exe`、`dist\wind_panel.exe`、`dist\wind_rerank_worker.exe`
   - `wind_input\target\release\TypeInputSetup.exe`（安装器会把自身复制为 `Uninstall.exe`）

   ```powershell
   pwsh -File .\scripts\sign-release.ps1 -Paths `
     dist\wind_tsf.dll,dist\wind_input.exe,dist\wind_panel.exe,`
     `dist\wind_rerank_worker.exe,wind_input\target\release\TypeInputSetup.exe `
     -CertThumbprint <证书 SHA-1 指纹>
   ```

   PFX 方式使用 `-PfxPath cert.pfx`，并把密码放在环境变量 `SIGN_CERT_PASSWORD`。
   脚本会调用 `signtool sign`（RFC3161 时间戳）并逐个 `signtool verify /pa`。

4. **签名之后**再运行 `pwsh -File .\scripts\package-release.ps1`，让安装器目录、payload 与全部 zip 携带已签名二进制。不要先打包再只给外层 exe 签名。

5. 可选的自检：

   ```powershell
   Get-AuthenticodeSignature .\dist\wind_input.exe | Format-List Status, SignerCertificate
   ```

### CI 中签名（规划）

在 GitHub Actions 中把 PFX 与密码放入受保护的 repository secrets，仅在 tag 发布任务中解码并调用同一签名脚本，随后打包并上传 Release。未配置证书时 CI 不执行签名步骤，发布说明需明确“未签名”。当前 CI（`.github/workflows/ci.yml`）只负责构建、单元测试与 MCP 冒烟，不发布 Release。

## 更新检查链路

- `scripts/package-release.ps1` 会生成 `release_assets/latest.json`（版本、各发布包大小与 SHA-256）并随 GitHub Release 上传。
- `scripts/check-update.ps1` 读取最新 Release 的 `latest.json`，与运行中服务（或 `docs/VERSION`）比较；`-Download <包名>` 只下载到用户目录并校验 SHA-256，不替换运行中的文件。
- 目前**没有后台静默自动更新**。更新方式：下载新的安装器或便携包，退出输入法后覆盖安装；用户词库位于 `%APPDATA%\WindInput`，不随程序升级删除。
- 自动更新（下载签名包、校验签名、替换失败回滚）尚未实现；其前提是发布产物和更新清单都有可信签名。在具备证书前不宣称自动更新可用。

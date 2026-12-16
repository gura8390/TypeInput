use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let product_root = manifest_dir.join("..").join("..").join("..");
    let version_file = product_root.join("docs/VERSION");
    let icon = product_root.join("wind_tsf/res/wind_input.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", version_file.display());
    println!("cargo:rerun-if-changed={}", icon.display());

    let app_version = std::fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.0".to_string());
    println!("cargo:rustc-env=WIND_APP_VERSION={app_version}");
    let numeric = app_version.split('-').next().unwrap_or("0.0.0");
    let mut n = numeric.split('.').map(|s| s.parse::<u16>().unwrap_or(0));
    let (major, minor, patch) = (
        n.next().unwrap_or(0),
        n.next().unwrap_or(0),
        n.next().unwrap_or(0),
    );
    let ver_quad = format!("{major}.{minor}.{patch}.0");
    let ver_u64 = ((major as u64) << 48) | ((minor as u64) << 32) | ((patch as u64) << 16);

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="com.typeinput.panel" version="0.1.0.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#;

    let mut res = winresource::WindowsResource::new();
    if let Ok(rc_path) = std::env::var("RC")
        && let Some(dir) = std::path::Path::new(&rc_path)
            .parent()
            .and_then(|p| p.to_str())
    {
        res.set_toolkit_path(dir);
    }
    res.set_icon(icon.to_str().expect("icon path utf-8"));
    res.set("ProductName", "TypeInput 控制面板");
    res.set("CompanyName", "TypeInput");
    res.set("FileDescription", "TypeInput 控制面板");
    res.set(
        "LegalCopyright",
        "Copyright © 清风输入法 (WindInput) 及 TypeInput 贡献者",
    );
    res.set("InternalName", "wind_panel");
    res.set("OriginalFilename", "wind_panel.exe");
    res.set("ProductVersion", &app_version);
    res.set("FileVersion", &ver_quad);
    res.set_version_info(winresource::VersionInfo::FILEVERSION, ver_u64);
    res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, ver_u64);
    res.set_manifest(manifest);
    if let Err(e) = res.compile() {
        println!("cargo:warning=控制面板 Windows 资源编译失败: {e}");
    }
}

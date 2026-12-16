use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let product_root = manifest_dir.join("..").join("..").join("..");
    let icon = product_root.join("wind_tsf/res/wind_input.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="com.typeinput.installer" version="0.1.0.0"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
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
        && let Some(dir) = std::path::Path::new(&rc_path).parent().and_then(|p| p.to_str())
    {
        res.set_toolkit_path(dir);
    }
    res.set_icon(icon.to_str().expect("icon path utf-8"));
    res.set("ProductName", "清风输入法 · TypeInput");
    res.set("CompanyName", "TypeInput");
    res.set("FileDescription", "清风输入法（TypeInput）安装与卸载程序");
    res.set("InternalName", "TypeInputSetup");
    res.set("OriginalFilename", "TypeInputSetup.exe");
    res.set("ProductVersion", "0.1.0");
    res.set("FileVersion", "0.1.0.0");
    res.set_manifest(manifest);

    if let Err(e) = res.compile() {
        println!("cargo:warning=安装器资源嵌入失败: {e}");
    }
}

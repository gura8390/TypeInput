//! Windows 登录自启动管理：仅通过启动文件夹 `.lnk` 快捷方式实现，不写入注册表。

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

const SHORTCUT_NAME: &str = "TypeInput.lnk";
/// 上游旧版本的自启动快捷方式名；升级/关闭时清掉，避免两个名称并存。
const LEGACY_SHORTCUT_NAME: &str = "清风输入法.lnk";

/// 返回当前用户的 Windows 启动文件夹路径：`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup`。
pub fn startup_dir() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("未能读取 APPDATA 环境变量")?;
    Ok(PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup"))
}

/// 返回本程序管理的启动快捷方式完整路径。
pub fn shortcut_path() -> Result<PathBuf> {
    Ok(startup_dir()?.join(SHORTCUT_NAME))
}

/// 旧版本快捷方式路径（升级清理用）。
pub fn legacy_shortcut_path() -> Result<PathBuf> {
    Ok(startup_dir()?.join(LEGACY_SHORTCUT_NAME))
}

/// 查询当前是否已启用开机自启动（检查启动文件夹快捷方式是否存在）。
pub fn is_enabled() -> bool {
    shortcut_path().map(|p| p.exists()).unwrap_or(false)
        || legacy_shortcut_path().map(|p| p.exists()).unwrap_or(false)
}

/// 开启或关闭开机自启动（幂等，重复开启不会产生重复项）。
#[cfg(windows)]
pub fn set_enabled(enabled: bool) -> Result<bool> {
    let link_path = shortcut_path()?;
    if let Ok(legacy) = legacy_shortcut_path()
        && legacy.exists()
    {
        let _ = std::fs::remove_file(&legacy);
    }
    if !enabled {
        if link_path.exists() {
            std::fs::remove_file(&link_path)
                .with_context(|| format!("移除启动快捷方式失败: {}", link_path.display()))?;
        }
        return Ok(false);
    }

    let exe = std::env::current_exe().context("未能获取当前可执行文件路径")?;
    let work_dir = exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    if let Some(parent) = link_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建启动目录失败: {}", parent.display()))?;
    }

    create_shortcut_com(&link_path, &exe, &work_dir, "TypeInput 后台服务")?;
    Ok(true)
}

#[cfg(not(windows))]
pub fn set_enabled(_enabled: bool) -> Result<bool> {
    anyhow::bail!("仅支持 Windows 平台开机自启动")
}

/// 通过 Win32 COM `IShellLinkW` + `IPersistFile` 直接创建 `.lnk` 快捷方式（无外部进程闪烁）。
#[cfg(windows)]
fn create_shortcut_com(
    link_path: &Path,
    target_exe: &Path,
    work_dir: &Path,
    description: &str,
) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};

    fn to_wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = init_hr.is_ok();
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _guard = ComGuard(need_uninit);

        let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .context("创建 IShellLinkW COM 对象失败")?;

        let target_w = to_wide(target_exe.as_os_str());
        let dir_w = to_wide(work_dir.as_os_str());
        let desc_w: Vec<u16> = description
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let link_w = to_wide(link_path.as_os_str());

        shell_link
            .SetPath(PCWSTR(target_w.as_ptr()))
            .context("设置快捷方式目标路径失败")?;
        shell_link
            .SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))
            .context("设置快捷方式工作目录失败")?;
        shell_link
            .SetDescription(PCWSTR(desc_w.as_ptr()))
            .context("设置快捷方式描述失败")?;
        shell_link
            .SetIconLocation(PCWSTR(target_w.as_ptr()), 0)
            .context("设置快捷方式图标失败")?;

        let persist: IPersistFile = shell_link.cast().context("获取 IPersistFile 接口失败")?;
        persist
            .Save(PCWSTR(link_w.as_ptr()), true)
            .with_context(|| format!("保存启动快捷方式失败: {}", link_path.display()))?;
    }
    Ok(())
}

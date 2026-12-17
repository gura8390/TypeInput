//! TypeInput 原生 Windows 安装与卸载向导。
//!
//! 特性：
//! - 零外部运行时依赖，纯 Win32 简体中文原生向导，支持 PerMonitorV2 DPI；
//! - 支持标准安装（`C:\Program Files\TypeInput`）、覆盖升级（DLL 被锁自动让路）、控制面板卸载；
//! - 开机自启动仅通过 Windows 启动文件夹 `.lnk` 快捷方式实现，不写入注册表 Run；
//! - 卸载前先写入 `.ime_disabled` 守卫，彻底杜绝旧宿主内存残留 `wind_tsf.dll` 自动复活后台服务；
//! - 支持 `--silent --install [--dir <路径>] [--no-autostart] [--no-launch]` 与 `--silent --uninstall [--purge-user-data]`。

#![windows_subsystem = "windows"]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, DEFAULT_GUI_FONT, GetStockObject, HBRUSH, HFONT,
};
use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW,
    CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL,
    GetMessageW, GetWindowTextLengthW, GetWindowTextW, HMENU, IDI_APPLICATION, LoadIconW,
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MSG, MessageBoxW, PostQuitMessage, RegisterClassW,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW, SetWindowTextW, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{Interface, PCWSTR, PWSTR};

const APP_DISPLAY_NAME: &str = "TypeInput";
const APP_VERSION: &str = env!("WIND_APP_VERSION");
const APP_PUBLISHER: &str = "TypeInput (基于 huanfeng/WindInput)";
const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\TypeInput";
const TIP_ID: &str =
    "0804:{99C2EE30-5C57-45A2-9C63-FB54B34FD90A}{99C2EE31-5C57-45A2-9C63-FB54B34FD90A}";
const STARTUP_LNK_NAME: &str = "TypeInput.lnk";
/// 上游旧版本使用的自启动快捷方式名；升级/卸载时清理，避免与新名称并存。
const LEGACY_STARTUP_LNK_NAME: &str = "清风输入法.lnk";
/// 旧版本开始菜单文件夹名；升级/卸载时清理。
const LEGACY_START_MENU_FOLDER: &str = "清风输入法";
/// 精简版已移除的 n-gram 模型与联想下一词表文件；升级安装时清理旧版本遗留。
const OBSOLETE_DATA_FILES: &[&str] = &[
    r"data\assoc\assoc_bigram.txt",
    r"data\schemas\pinyin\grammar\wanxiang-mini.gram",
];
/// 上述文件所在的数据目录；仅在清空后删除，避免误删用户自行放置的文件。
const OBSOLETE_DATA_DIRS: &[&str] = &[r"data\assoc", r"data\schemas\pinyin\grammar"];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const ID_EDIT_DIR: isize = 101;
const ID_CHK_AUTOSTART: isize = 102;
const ID_CHK_LAUNCH: isize = 103;
const ID_CHK_KEEP_USER: isize = 104;
const ID_BTN_ACTION: isize = 201;
const ID_BTN_CLOSE: isize = 202;
const ID_LBL_STATUS: isize = 301;

struct UiHandles {
    is_uninstall: bool,
    hwnd: isize,
    edit_dir: isize,
    chk_autostart: isize,
    chk_launch: isize,
    chk_keep_user: isize,
    btn_action: isize,
    lbl_status: isize,
}

static UI: OnceLock<Mutex<UiHandles>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn is_uninstall_mode(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--uninstall") {
        return true;
    }
    if args.iter().any(|a| a == "--install") {
        return false;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .is_some_and(|n| n.contains("uninstall"))
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "--silent");
    let uninstall = is_uninstall_mode(&args);

    if silent {
        let res = if uninstall {
            let purge = args.iter().any(|a| a == "--purge-user-data");
            let dir = find_arg(&args, "--dir")
                .map(PathBuf::from)
                .or_else(detect_installed_dir)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR));
            perform_uninstall(&dir, !purge, |_| {})
        } else {
            let dir = find_arg(&args, "--dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR));
            let autostart = !args.iter().any(|a| a == "--no-autostart");
            let launch = !args.iter().any(|a| a == "--no-launch");
            perform_install(&dir, autostart, launch, |_| {})
        };
        match res {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
    }

    if let Err(e) = run_gui(uninstall) {
        show_msg(HWND::default(), "发生错误", &format!("{e:#}"), true);
        std::process::exit(1);
    }
}

fn find_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn run_gui(is_uninstall: bool) -> Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null())?;
        let class_name = wide("TypeInputInstallerWindow");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut _),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let win_w = 540;
        let win_h = if is_uninstall { 300 } else { 370 };
        let scr_w = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CXSCREEN);
        let scr_h = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CYSCREEN);
        let pos_x = (scr_w - win_w) / 2;
        let pos_y = (scr_h - win_h) / 2;

        let title = if is_uninstall {
            format!("卸载 {APP_DISPLAY_NAME}")
        } else {
            format!("{APP_DISPLAY_NAME} 安装向导 v{APP_VERSION}")
        };
        let title_w = wide(&title);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            pos_x,
            pos_y,
            win_w,
            win_h,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )?;

        let font = HFONT(GetStockObject(DEFAULT_GUI_FONT).0);

        let make_ctrl = |cls: &str,
                         text: &str,
                         style: u32,
                         x: i32,
                         y: i32,
                         w: i32,
                         h: i32,
                         id: isize|
         -> HWND {
            let cw = wide(cls);
            let tw = wide(text);
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cw.as_ptr()),
                PCWSTR(tw.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
                x,
                y,
                w,
                h,
                hwnd,
                HMENU(id as *mut _),
                hinst,
                None,
            )
            .unwrap_or_default();
            SendMessageW(child, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            child
        };

        let mut edit_dir = HWND::default();
        let mut chk_autostart = HWND::default();
        let mut chk_launch = HWND::default();
        let mut chk_keep_user = HWND::default();

        if is_uninstall {
            let cur_dir = detect_installed_dir()
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR))
                .display()
                .to_string();
            make_ctrl(
                "STATIC",
                &format!(
                    "即将从本机卸载 {APP_DISPLAY_NAME}：\n\
                     • 移除系统语言栏条目并注销 TSF 输入法外壳\n\
                     • 停止后台服务与外置 Transformer 重排进程\n\
                     • 清理开始菜单、启动快捷方式与安装目录（{cur_dir}）"
                ),
                0,
                24,
                20,
                480,
                84,
                0,
            );
            chk_keep_user = make_ctrl(
                "BUTTON",
                "保留个人词频与配置文件（%APPDATA%\\WindInput）",
                (BS_AUTOCHECKBOX as u32) | WS_TABSTOP.0,
                24,
                118,
                460,
                24,
                ID_CHK_KEEP_USER,
            );
            SendMessageW(chk_keep_user, BM_SETCHECK, WPARAM(1), LPARAM(0));
        } else {
            make_ctrl(
                "STATIC",
                &format!(
                    "{APP_DISPLAY_NAME} v{APP_VERSION}\n\
                     极简、低内存 Windows 双拼输入法（基于 huanfeng/WindInput 精简）\n\
                     内置小鹤双拼、白霜拼音词库与外置纯 CPU Transformer 整句重排（120秒闲置自动卸载）"
                ),
                0,
                24,
                18,
                480,
                64,
                0,
            );
            make_ctrl("STATIC", "安装目录：", 0, 24, 96, 80, 22, 0);
            let default_dir = detect_installed_dir()
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR))
                .display()
                .to_string();
            edit_dir = make_ctrl(
                "EDIT",
                &default_dir,
                WS_BORDER.0 | WS_TABSTOP.0 | (ES_AUTOHSCROLL as u32),
                104,
                93,
                400,
                26,
                ID_EDIT_DIR,
            );
            chk_autostart = make_ctrl(
                "BUTTON",
                "登录时自动启动（在 Windows 启动文件夹创建快捷方式，不写注册表）",
                (BS_AUTOCHECKBOX as u32) | WS_TABSTOP.0,
                24,
                136,
                480,
                24,
                ID_CHK_AUTOSTART,
            );
            SendMessageW(chk_autostart, BM_SETCHECK, WPARAM(1), LPARAM(0));
            chk_launch = make_ctrl(
                "BUTTON",
                "安装完成后立即启动输入法服务",
                (BS_AUTOCHECKBOX as u32) | WS_TABSTOP.0,
                24,
                168,
                460,
                24,
                ID_CHK_LAUNCH,
            );
            SendMessageW(chk_launch, BM_SETCHECK, WPARAM(1), LPARAM(0));
        }

        let status_y = if is_uninstall { 164 } else { 216 };
        let lbl_status = make_ctrl(
            "STATIC",
            if is_uninstall {
                "就绪：点击「确认卸载」开始卸载。"
            } else {
                "就绪：点击「开始安装」将部署输入法并自动加入系统中文输入法列表。"
            },
            0,
            24,
            status_y,
            480,
            44,
            ID_LBL_STATUS,
        );

        let btn_y = if is_uninstall { 216 } else { 276 };
        let btn_action = make_ctrl(
            "BUTTON",
            if is_uninstall {
                "确认卸载"
            } else {
                "开始安装"
            },
            (BS_DEFPUSHBUTTON as u32) | WS_TABSTOP.0,
            274,
            btn_y,
            110,
            34,
            ID_BTN_ACTION,
        );
        make_ctrl(
            "BUTTON",
            "关闭",
            (BS_PUSHBUTTON as u32) | WS_TABSTOP.0,
            394,
            btn_y,
            110,
            34,
            ID_BTN_CLOSE,
        );

        let _ = UI.set(Mutex::new(UiHandles {
            is_uninstall,
            hwnd: hwnd.0 as isize,
            edit_dir: edit_dir.0 as isize,
            chk_autostart: chk_autostart.0 as isize,
            chk_launch: chk_launch.0 as isize,
            chk_keep_user: chk_keep_user.0 as isize,
            btn_action: btn_action.0 as isize,
            lbl_status: lbl_status.0 as isize,
        }));

        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            if id == ID_BTN_CLOSE {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            if id == ID_BTN_ACTION {
                on_action_clicked();
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn set_status_text(lbl_hwnd: isize, text: &str) {
    let w = wide(text);
    unsafe {
        let _ = SetWindowTextW(HWND(lbl_hwnd as *mut _), PCWSTR(w.as_ptr()));
    }
}

fn read_window_text(hwnd: isize) -> String {
    unsafe {
        let h = HWND(hwnd as *mut _);
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let got = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

fn is_checked(hwnd: isize) -> bool {
    unsafe { SendMessageW(HWND(hwnd as *mut _), BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 }
}

fn on_action_clicked() {
    let Some(lock) = UI.get() else { return };
    let (is_uninstall, hwnd, btn_action, lbl_status, dir_str, autostart, launch, keep_user) = {
        let u = lock.lock().unwrap_or_else(|e| e.into_inner());
        let dir_str = if u.is_uninstall {
            detect_installed_dir()
                .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR))
                .display()
                .to_string()
        } else {
            read_window_text(u.edit_dir).trim().to_string()
        };
        (
            u.is_uninstall,
            u.hwnd,
            u.btn_action,
            u.lbl_status,
            dir_str,
            if u.is_uninstall {
                false
            } else {
                is_checked(u.chk_autostart)
            },
            if u.is_uninstall {
                false
            } else {
                is_checked(u.chk_launch)
            },
            if u.is_uninstall {
                is_checked(u.chk_keep_user)
            } else {
                true
            },
        )
    };

    unsafe {
        let _ = EnableWindow(HWND(btn_action as *mut _), false);
    }

    let target = PathBuf::from(if dir_str.is_empty() {
        DEFAULT_INSTALL_DIR
    } else {
        &dir_str
    });

    let res = if is_uninstall {
        perform_uninstall(&target, keep_user, |s| set_status_text(lbl_status, s))
    } else {
        perform_install(&target, autostart, launch, |s| {
            set_status_text(lbl_status, s)
        })
    };

    match res {
        Ok(()) => {
            if is_uninstall {
                set_status_text(lbl_status, "卸载完成！TypeInput 已从系统移除。");
                show_msg(
                    HWND(hwnd as *mut _),
                    "卸载完成",
                    "TypeInput 已成功卸载。",
                    false,
                );
            } else {
                set_status_text(
                    lbl_status,
                    "安装完成！按 Win + Space 切换到「TypeInput」即可使用。",
                );
                show_msg(
                    HWND(hwnd as *mut _),
                    "安装完成",
                    "TypeInput 已安装成功！\n\n请按 Win + Space 切换到「TypeInput」体验。",
                    false,
                );
            }
            unsafe {
                let _ = DestroyWindow(HWND(hwnd as *mut _));
            }
        }
        Err(e) => {
            set_status_text(lbl_status, &format!("操作失败：{e}"));
            show_msg(
                HWND(hwnd as *mut _),
                "操作失败",
                &format!("执行过程中发生错误：\n{e:#}"),
                true,
            );
            unsafe {
                let _ = EnableWindow(HWND(btn_action as *mut _), true);
            }
        }
    }
}

fn show_msg(hwnd: HWND, title: &str, text: &str, is_err: bool) {
    let t = wide(title);
    let m = wide(text);
    let flags = MB_OK
        | if is_err {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
    unsafe {
        MessageBoxW(hwnd, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), flags);
    }
}

fn locate_payload_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("无法获取安装器所在目录")?;
    let sub = base.join("payload");
    if sub.join("wind_input.exe").is_file() {
        return Ok(sub);
    }
    if base.join("wind_input.exe").is_file() {
        // Cargo 的 target/release 同时含 wind_input.exe 与 deps/.fingerprint；若直接运行其中
        // 的安装器，会把整份构建产物当载荷复制进安装目录。只接受干净的分发目录。
        if base.join(".fingerprint").is_dir() || base.join("deps").is_dir() {
            bail!(
                "安装器位于 Rust 构建输出目录，不能直接安装。\n请先运行 scripts/package-release.ps1，\
                 再运行 release_assets 中带 payload/ 的安装器目录，或解压 Installer.zip 后再运行。"
            );
        }
        return Ok(base.to_path_buf());
    }
    bail!(
        "未在 {} 或其 payload 子目录中找到 wind_input.exe 安装载荷。",
        base.display()
    )
}

fn detect_installed_dir() -> Option<PathBuf> {
    let ps =
        r#"(Get-ItemProperty 'HKLM:\SOFTWARE\WindInput' -ErrorAction SilentlyContinue).InstallDir"#;
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !s.is_empty() {
        return Some(PathBuf::from(s));
    }
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    if parent.join("wind_input.exe").is_file() {
        return Some(parent.to_path_buf());
    }
    None
}

fn stop_running_services(install_dir: &Path) {
    let _ = std::fs::write(install_dir.join(".ime_disabled"), b"");
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/IM", "wind_input.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/IM", "wind_rerank_worker.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    std::thread::sleep(std::time::Duration::from_millis(300));
}

fn copy_file_replacing(src: &Path, dst: &Path) -> Result<()> {
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    if std::fs::copy(src, dst).is_ok() {
        return Ok(());
    }
    // 文件被宿主进程锁定时，先改名让路并登记重启删除
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let old = dst.with_extension(format!("old_{ts}"));
    let _ = std::fs::rename(dst, &old);
    schedule_delete_on_reboot(&old);
    std::fs::copy(src, dst)
        .with_context(|| format!("复制文件失败: {} -> {}", src.display(), dst.display()))?;
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path, skip_names: &[&str]) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if skip_names
            .iter()
            .any(|&s| s.eq_ignore_ascii_case(&name_str))
        {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            copy_dir_recursive(&from, &to, skip_names)?;
        } else {
            copy_file_replacing(&from, &to)?;
        }
    }
    Ok(())
}

fn schedule_delete_on_reboot(path: &Path) {
    let w = wide_os(path.as_os_str());
    unsafe {
        let _ = MoveFileExW(
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        );
    }
}

fn reg_set_sz(subkey: &str, name: &str, val: &str) -> Result<()> {
    let sk = wide(subkey);
    let vn = wide(name);
    let vv = wide(val);
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sk.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        ensure!(status.is_ok(), "创建注册表键 {subkey} 失败: {status:?}");
        let bytes = std::slice::from_raw_parts(vv.as_ptr() as *const u8, vv.len() * 2);
        let st2 = RegSetValueExW(hkey, PCWSTR(vn.as_ptr()), 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        ensure!(st2.is_ok(), "写入注册表值 {subkey}\\{name} 失败: {st2:?}");
    }
    Ok(())
}

fn reg_delete_value(subkey: &str, name: &str) {
    let sk = wide(subkey);
    let vn = wide(name);
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sk.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, PCWSTR(vn.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

fn reg_delete_tree(subkey: &str) {
    let sk = wide(subkey);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(sk.as_ptr()));
    }
}

fn create_shortcut(
    link_path: &Path,
    target_exe: &Path,
    args: &str,
    work_dir: &Path,
    desc: &str,
) -> Result<()> {
    if let Some(p) = link_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uninit = hr.is_ok();
        struct Guard(bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _g = Guard(uninit);

        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target_w = wide_os(target_exe.as_os_str());
        let args_w = wide(args);
        let dir_w = wide_os(work_dir.as_os_str());
        let desc_w = wide(desc);
        let link_w = wide_os(link_path.as_os_str());

        sl.SetPath(PCWSTR(target_w.as_ptr()))?;
        if !args.is_empty() {
            sl.SetArguments(PCWSTR(args_w.as_ptr()))?;
        }
        sl.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))?;
        sl.SetDescription(PCWSTR(desc_w.as_ptr()))?;
        sl.SetIconLocation(PCWSTR(target_w.as_ptr()), 0)?;

        let pf: IPersistFile = sl.cast()?;
        pf.Save(PCWSTR(link_w.as_ptr()), true)?;
    }
    Ok(())
}

fn startup_shortcut_path() -> Option<PathBuf> {
    startup_shortcut_path_named(STARTUP_LNK_NAME)
}

fn legacy_startup_shortcut_path() -> Option<PathBuf> {
    startup_shortcut_path_named(LEGACY_STARTUP_LNK_NAME)
}

fn startup_shortcut_path_named(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| {
        PathBuf::from(a)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join(name)
    })
}

fn start_menu_dir() -> PathBuf {
    start_menu_dir_named("TypeInput")
}

fn legacy_start_menu_dir() -> PathBuf {
    start_menu_dir_named(LEGACY_START_MENU_FOLDER)
}

fn start_menu_dir_named(name: &str) -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join(name)
}

fn run_ps(script: &str) -> Result<()> {
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context("调用 PowerShell 失败")?;
    ensure!(status.success(), "PowerShell 命令执行失败: {status}");
    Ok(())
}

fn perform_install<F: Fn(&str)>(
    install_dir: &Path,
    autostart: bool,
    launch_after: bool,
    progress: F,
) -> Result<()> {
    let payload = locate_payload_dir()?;
    progress("步骤 1/6：停止旧版服务并准备安装目录...");
    let _ = std::fs::create_dir_all(install_dir);
    stop_running_services(install_dir);

    progress("步骤 2/6：复制程序文件、词库与本地重排模型（请稍候）...");
    // 标准安装版显式跳过便携标记与便携批处理脚本，用户数据存入 %APPDATA%\WindInput
    copy_dir_recursive(
        &payload,
        install_dir,
        &[
            "portable_mode",
            ".ime_disabled",
            "localdata",
            "userdata",
            "register_ime.ps1",
            "unregister_ime.ps1",
            "注册并启动输入法.bat",
            "卸载并停止输入法.bat",
        ],
    )?;

    // 精简版不再携带 n-gram 模型与联想下一词表，清理旧版本保留在新载荷之外的遗留文件。
    for rel in OBSOLETE_DATA_FILES {
        let _ = std::fs::remove_file(install_dir.join(rel));
    }
    for rel in OBSOLETE_DATA_DIRS {
        let _ = std::fs::remove_dir(install_dir.join(rel));
    }

    // 复制自身为标准卸载程序 Uninstall.exe
    let self_exe = std::env::current_exe()?;
    let uninstall_exe = install_dir.join("Uninstall.exe");
    if self_exe != uninstall_exe {
        copy_file_replacing(&self_exe, &uninstall_exe)?;
    }

    progress("步骤 3/6：部署系统级 TSF 输入法外壳...");
    let sys_ime_dir = PathBuf::from(r"C:\Windows\System32\IME\TypeInput");
    let tsf_src = install_dir.join("wind_tsf.dll");
    let tsf_sys = sys_ime_dir.join("wind_tsf.dll");
    copy_file_replacing(&tsf_src, &tsf_sys)?;

    reg_set_sz(
        r"SOFTWARE\WindInput",
        "InstallDir",
        &install_dir.display().to_string(),
    )?;

    let _ = Command::new("icacls.exe")
        .args([
            tsf_sys.to_string_lossy().as_ref(),
            "/grant",
            "*S-1-15-2-1:(RX)",
            "/c",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    let reg_st = Command::new("regsvr32.exe")
        .args(["/s", tsf_sys.to_string_lossy().as_ref()])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context("执行 regsvr32 失败")?;
    ensure!(reg_st.success(), "regsvr32 注册 wind_tsf.dll 失败");

    progress("步骤 4/6：添加到系统中文输入法列表并设为第一优先级...");
    let add_tip_ps = format!(
        "$ErrorActionPreference='Stop'; $tip='{TIP_ID}'; $list=Get-WinUserLanguageList; \
         $zh=$list|Where-Object{{$_.LanguageTag -like 'zh-Hans*' -or $_.LanguageTag -like 'zh-CN*'}}|Select-Object -First 1; \
         if(-not $zh){{$list.Add('zh-Hans-CN'); $zh=$list|Where-Object{{$_.LanguageTag -like 'zh-Hans*'}}|Select-Object -First 1}}; \
         if($zh){{while($zh.InputMethodTips.Remove($tip)){{}}; $zh.InputMethodTips.Insert(0,$tip); Set-WinUserLanguageList -LanguageList $list -Force}}; \
         try{{Set-WinDefaultInputMethodOverride -InputTip $tip -ErrorAction Stop}}catch{{Write-Output ('默认输入法覆盖设置未生效: ' + $_.Exception.Message)}}"
    );
    let _ = run_ps(&add_tip_ps);

    progress("步骤 5/6：创建开始菜单快捷方式与控制面板卸载项...");
    let main_exe = install_dir.join("wind_input.exe");
    let sm = start_menu_dir();
    let legacy_sm = legacy_start_menu_dir();
    if legacy_sm.exists() {
        let _ = std::fs::remove_dir_all(&legacy_sm);
    }
    let _ = create_shortcut(
        &sm.join("启动 TypeInput.lnk"),
        &main_exe,
        "",
        install_dir,
        "启动 TypeInput 后台服务",
    );
    let _ = create_shortcut(
        &sm.join("卸载 TypeInput.lnk"),
        &uninstall_exe,
        "--uninstall",
        install_dir,
        "卸载 TypeInput",
    );

    // 开机自启动：严格使用 Windows 启动文件夹快捷方式，不写注册表
    if let Some(legacy_lnk) = legacy_startup_shortcut_path()
        && legacy_lnk.exists()
    {
        let _ = std::fs::remove_file(&legacy_lnk);
    }
    if let Some(lnk) = startup_shortcut_path() {
        if autostart {
            let _ = create_shortcut(&lnk, &main_exe, "", install_dir, "TypeInput 后台服务");
        } else if lnk.exists() {
            let _ = std::fs::remove_file(&lnk);
        }
    }

    let uninst_key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\TypeInput";
    reg_set_sz(uninst_key, "DisplayName", APP_DISPLAY_NAME)?;
    reg_set_sz(uninst_key, "DisplayVersion", APP_VERSION)?;
    reg_set_sz(uninst_key, "Publisher", APP_PUBLISHER)?;
    reg_set_sz(
        uninst_key,
        "InstallLocation",
        &install_dir.display().to_string(),
    )?;
    reg_set_sz(
        uninst_key,
        "DisplayIcon",
        &format!("{},0", main_exe.display()),
    )?;
    reg_set_sz(
        uninst_key,
        "UninstallString",
        &format!("\"{}\" --uninstall", uninstall_exe.display()),
    )?;
    reg_set_sz(
        uninst_key,
        "QuietUninstallString",
        &format!("\"{}\" --silent --uninstall", uninstall_exe.display()),
    )?;

    // 解除禁用守卫
    let _ = std::fs::remove_file(install_dir.join(".ime_disabled"));

    if launch_after {
        progress("步骤 6/6：正在以当前用户身份启动输入法服务...");
        // 通过 explorer.exe 代理启动，避免以提升的管理员令牌运行 wind_input.exe
        let _ = Command::new("explorer.exe")
            .arg(main_exe.as_os_str())
            .spawn();
    } else {
        progress("步骤 6/6：安装完成。");
    }

    Ok(())
}

fn perform_uninstall<F: Fn(&str)>(
    install_dir: &Path,
    keep_user_data: bool,
    progress: F,
) -> Result<()> {
    progress("步骤 1/5：写入防复活守卫并移除系统输入法列表...");
    let _ = std::fs::write(install_dir.join(".ime_disabled"), b"");

    let rm_tip_ps = format!(
        "$ErrorActionPreference='Stop'; $tip='{TIP_ID}'; $list=Get-WinUserLanguageList; \
         $zh=$list|Where-Object{{$_.LanguageTag -like 'zh-Hans*' -or $_.LanguageTag -like 'zh-CN*'}}|Select-Object -First 1; \
         if($zh -and ($zh.InputMethodTips -contains $tip)){{while($zh.InputMethodTips.Remove($tip)){{}}; Set-WinUserLanguageList -LanguageList $list -Force}}; \
         try{{$ov=Get-WinDefaultInputMethodOverride -ErrorAction Stop; if($ov -eq $tip){{Set-WinDefaultInputMethodOverride -InputTip '' -ErrorAction Stop}}}}catch{{}}"
    );
    let _ = run_ps(&rm_tip_ps);

    progress("步骤 2/5：注销 TSF 外壳并清理注册表...");
    reg_delete_value(r"SOFTWARE\WindInput", "InstallDir");
    let sys_tsf = PathBuf::from(r"C:\Windows\System32\IME\TypeInput\wind_tsf.dll");
    for dll in [&sys_tsf, &install_dir.join("wind_tsf.dll")] {
        if dll.exists() {
            let _ = Command::new("regsvr32.exe")
                .args(["/u", "/s", dll.to_string_lossy().as_ref()])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
    }
    reg_delete_tree(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\TypeInput");

    progress("步骤 3/5：停止后台服务与重排进程...");
    stop_running_services(install_dir);

    progress("步骤 4/5：移除启动文件夹与开始菜单快捷方式...");
    for lnk in [startup_shortcut_path(), legacy_startup_shortcut_path()]
        .into_iter()
        .flatten()
    {
        if lnk.exists() {
            let _ = std::fs::remove_file(&lnk);
        }
    }
    for sm in [start_menu_dir(), legacy_start_menu_dir()] {
        if sm.exists() {
            let _ = std::fs::remove_dir_all(&sm);
        }
    }

    progress("步骤 5/5：清理安装目录与系统 DLL 副本...");
    if sys_tsf.exists() && std::fs::remove_file(&sys_tsf).is_err() {
        schedule_delete_on_reboot(&sys_tsf);
    }
    if let Some(p) = sys_tsf.parent() {
        let _ = std::fs::remove_dir(p);
    }

    if !keep_user_data && let Some(appdata) = std::env::var_os("APPDATA") {
        let user_dir = PathBuf::from(appdata).join("WindInput");
        if user_dir.exists() {
            let _ = std::fs::remove_dir_all(&user_dir);
        }
    }

    // 清理安装目录内可删文件（Uninstall.exe 自身与被锁文件标记重启后删除）
    if install_dir.exists() {
        let self_exe = std::env::current_exe().ok();
        if let Ok(entries) = std::fs::read_dir(install_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if self_exe.as_ref().is_some_and(|s| s == &p) {
                    schedule_delete_on_reboot(&p);
                    continue;
                }
                let ok = if p.is_dir() {
                    std::fs::remove_dir_all(&p).is_ok()
                } else {
                    std::fs::remove_file(&p).is_ok()
                };
                if !ok {
                    schedule_delete_on_reboot(&p);
                }
            }
        }
        if std::fs::remove_dir(install_dir).is_err() {
            schedule_delete_on_reboot(install_dir);
        }
    }

    let _ = PWSTR::null();
    Ok(())
}

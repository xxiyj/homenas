use crate::store::App;
use anyhow::{Result, bail};
use std::{
    path::Path,
    ptr::{null, null_mut},
    sync::{Arc, OnceLock},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{LibraryLoader::*, Registry::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
pub fn replace_file(from: &Path, to: &Path) -> Result<()> {
    unsafe {
        if MoveFileExW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
pub fn disk_space(path: &Path) -> Option<(u64, u64, String)> {
    let path = wide(path);
    let (mut available, mut total, mut free) = (0, 0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, &mut free) };
    if ok == 0 {
        return None;
    }
    let mut volume = vec![0u16; 32768];
    if unsafe { GetVolumePathNameW(path.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) } == 0 {
        return None;
    }
    let len = volume.iter().position(|c| *c == 0).unwrap_or(volume.len());
    let id = crate::store::hash(&String::from_utf16_lossy(&volume[..len]).to_lowercase());
    Some((total, available, id))
}
pub fn secure_file(path: &Path) -> Result<()> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut size = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size);
        let mut buf = vec![0u8; size as usize];
        if GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size) == 0 {
            CloseHandle(token);
            return Err(std::io::Error::last_os_error().into());
        }
        CloseHandle(token);
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let sid_str = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        let sddl = wide(format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid_str})"));
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let ok = SetFileSecurityW(
            wide(path).as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            sd,
        );
        LocalFree(sd);
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
pub fn autostart(enabled: bool) -> Result<()> {
    unsafe {
        let mut key = null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        );
        if status != 0 {
            bail!("无法配置登录自启：{status}");
        }
        let name = wide("HomeNAS-Rust");
        let status = if enabled {
            let exe = std::env::current_exe()?;
            let command = wide(format!("\"{}\" --background", exe.display()));
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        } else {
            let r = RegDeleteValueW(key, name.as_ptr());
            if r == ERROR_FILE_NOT_FOUND { 0 } else { r }
        };
        RegCloseKey(key);
        if status != 0 {
            bail!("无法保存登录自启：{status}");
        }
    }
    Ok(())
}
pub fn open(target: &str) {
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(target).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("HomeNAS").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn choose_port(port: u16, next: u16) -> bool {
    unsafe {
        MessageBoxW(null_mut(),wide(format!("端口 {port} 已被其他程序占用（可能是旧版 HomeNAS）。\n\n是否改用可用端口 {next}？选择将保存，下次继续使用。\n选择“否”后可关闭占用程序再启动。这里不会停止其他服务。")).as_ptr(),wide("HomeNAS 端口冲突").as_ptr(),MB_YESNO|MB_ICONWARNING)==IDYES
    }
}
pub fn firewall(port: u16) -> Result<()> {
    unsafe {
        let exe = std::env::current_exe()?;
        let params = wide(format!("--firewall {port}"));
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        let verb = wide("runas");
        info.lpVerb = verb.as_ptr();
        let file = wide(exe);
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        WaitForSingleObject(info.hProcess, 30000);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if code != 0 {
            bail!("防火墙配置未完成（{code}），可稍后重试");
        }
    }
    Ok(())
}
pub fn firewall_helper(port: u16) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe()?;
    let netsh =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()))
            .join("System32/netsh.exe");
    let out = std::process::Command::new(netsh)
        .args([
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &format!("name=HomeNAS Rust {port}"),
            "dir=in",
            "action=allow",
            "protocol=TCP",
            &format!("localport={port}"),
            "remoteip=LocalSubnet",
            "profile=private",
            &format!("program={}", exe.display()),
            "enable=yes",
        ])
        .creation_flags(0x08000000)
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stdout));
    }
    Ok(())
}
static APP: OnceLock<Arc<App>> = OnceLock::new();
static CLASS: OnceLock<Vec<u16>> = OnceLock::new();
pub struct Instance(HANDLE);
unsafe impl Send for Instance {}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn instance(base: &Path, background: bool) -> Result<Option<Instance>> {
    let id = &crate::store::hash(crate::paths::norm(base))[..24];
    let class = wide(format!("HomeNAS-Rust-{id}"));
    let _ = CLASS.set(class.clone());
    unsafe {
        let mutex = CreateMutexW(
            null(),
            0,
            wide(format!("Local\\HomeNAS-Rust-{id}")).as_ptr(),
        );
        if mutex.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            if !background {
                let wnd = FindWindowW(class.as_ptr(), null());
                if !wnd.is_null() {
                    PostMessageW(wnd, WM_APP + 2, 0, 0);
                } else {
                    message("HomeNAS 正在启动，请稍后再次双击。");
                }
            }
            return Ok(None);
        }
        Ok(Some(Instance(mutex)))
    }
}
pub fn url(app: &App) -> String {
    format!(
        "http://127.0.0.1:{}/",
        app.store.lock().unwrap().config.port
    )
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(app) = APP.get() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        if msg == WM_APP + 2 {
            open(&url(app));
            return 0;
        }
        if msg == WM_APP + 1 && (l as u32 == WM_RBUTTONUP || l as u32 == WM_LBUTTONDBLCLK) {
            if l as u32 == WM_LBUTTONDBLCLK {
                open(&url(app));
                return 0;
            }
            let menu = CreatePopupMenu();
            let enabled = app.store.lock().unwrap().config.autostart;
            for (id, title) in [
                (1, "打开管理页"),
                (2, "查看地址"),
                (3, "登录后自动启动"),
                (4, "打开日志"),
                (5, "退出"),
            ] {
                AppendMenuW(
                    menu,
                    MF_STRING | if id == 3 && enabled { MF_CHECKED } else { 0 },
                    id,
                    wide(title).as_ptr(),
                );
            }
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            match choice {
                1 => open(&url(app)),
                2 => {
                    let c = app.store.lock().unwrap().config.clone();
                    let mut text = format!(
                        "本机：http://127.0.0.1:{}/\n局域网访问：{}",
                        c.port,
                        if c.lan { "已启用" } else { "未启用" }
                    );
                    if c.lan {
                        if let Ok(ip) = local_ip() {
                            text.push_str(&format!("\n局域网：http://{ip}:{}/", c.port));
                        }
                    }
                    message(&text);
                }
                3 => {
                    let mut s = app.store.lock().unwrap();
                    let enabled = !s.config.autostart;
                    match autostart(enabled) {
                        Ok(()) => {
                            s.config.autostart = enabled;
                            if let Err(e) = app.save(&s.config) {
                                message(&e.to_string());
                            }
                        }
                        Err(e) => message(&e.to_string()),
                    }
                }
                4 => open(&app.base.join("logs").to_string_lossy()),
                5 => {
                    app.shutdown.cancel();
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            return 0;
        }
        if msg == WM_DESTROY {
            let mut ni: NOTIFYICONDATAW = std::mem::zeroed();
            ni.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            ni.hWnd = hwnd;
            ni.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &ni);
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
pub fn tray(app: Arc<App>) -> Result<()> {
    let _ = APP.set(app.clone());
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = CLASS.get().unwrap();
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("HomeNAS").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut ni: NOTIFYICONDATAW = std::mem::zeroed();
        ni.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        ni.hWnd = hwnd;
        ni.uID = 1;
        ni.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        ni.uCallbackMessage = WM_APP + 1;
        ni.hIcon = LoadIconW(instance, 1usize as *const u16);
        let tip = wide("HomeNAS · 家庭私有云");
        ni.szTip[..tip.len()].copy_from_slice(&tip);
        if Shell_NotifyIconW(NIM_ADD, &ni) == 0 {
            bail!("无法创建托盘图标");
        }
        let mut msg: MSG = std::mem::zeroed();
        loop {
            if app.shutdown.is_cancelled() {
                DestroyWindow(hwnd);
                break;
            }
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    Ok(())
}
pub fn local_ip() -> Result<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
    s.connect("192.0.2.1:80")?;
    Ok(s.local_addr()?.ip().to_string())
}

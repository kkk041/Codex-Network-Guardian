use crate::sub::R;
use serde::{Deserialize, Serialize};
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command, ptr::*};
use windows_sys::Win32::{
    Foundation::*, Security::Cryptography::*, System::Diagnostics::ToolHelp::*,
};
use winreg::{enums::*, RegKey};
pub fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("CodexNetworkGuardian")
}
pub fn verge_core() -> Option<PathBuf> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Clash Verge";
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .flat_map(|h| [KEY_WOW64_64KEY, KEY_WOW64_32KEY].map(|view| (h, view)))
        .find_map(|(h, view)| {
            let key = RegKey::predef(h)
                .open_subkey_with_flags(KEY, KEY_READ | view)
                .ok()?;
            let location: String = key.get_value("InstallLocation").ok()?;
            let exe = PathBuf::from(location.trim().trim_matches('"')).join("verge-mihomo.exe");
            (exe.is_absolute() && exe.is_file()).then_some(exe)
        })
}
pub fn instance(dir: &std::path::Path) -> std::io::Result<Option<fs::File>> {
    fs::create_dir_all(dir)?;
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("instance.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}
pub fn crypt(data: &[u8], encrypt: bool) -> R<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as _,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ok = if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), 1, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), 1, &mut out)
        };
        if ok == 0 {
            return Err("Windows 无法保护或读取本地数据，请使用保存订阅时的 Windows 账户。".into());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}
pub fn save(name: &str, bytes: &[u8]) -> R<()> {
    let temp = root().join(format!("{name}.tmp"));
    fs::create_dir_all(root())
        .and_then(|_| fs::write(&temp, bytes))
        .and_then(|_| fs::rename(temp, root().join(name)))
        .map_err(|_| "设置没能保存到电脑，请检查磁盘空间和文件夹权限。".into())
}
pub fn codex() -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut p = PROCESSENTRY32W::default();
        p.dwSize = std::mem::size_of_val(&p) as u32;
        let mut ok = Process32FirstW(snap, &mut p);
        while ok != 0 {
            let n = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
            if String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case("codex.exe") {
                CloseHandle(snap);
                return true;
            }
            ok = Process32NextW(snap, &mut p)
        }
        CloseHandle(snap);
        false
    }
}
pub fn saver() -> bool {
    use windows_sys::Win32::System::Power::*;
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) != 0 && status.SystemStatusFlag == 1 }
}

// UDP connect selects a source address without sending a packet. This is a
// routing hint, not an Internet or DNS health test.
pub fn route_hint() -> Option<std::net::IpAddr> {
    use std::net::UdpSocket;
    [
        ("0.0.0.0:0", "192.0.2.1:443"),
        ("[::]:0", "[2001:db8::1]:443"),
    ]
    .into_iter()
    .find_map(|(bind, dest)| {
        let s = UdpSocket::bind(bind).ok()?;
        s.connect(dest).ok()?;
        let ip = s.local_addr().ok()?.ip();
        (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
    })
}
fn run_key() -> std::io::Result<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        KEY_READ | KEY_SET_VALUE,
    )
}
const NAME: &str = "CodexNetworkGuardian";
pub fn startup() -> bool {
    run_key()
        .and_then(|k| k.get_value::<String, _>(NAME))
        .is_ok()
}
pub fn autostart(enable: bool) -> R<()> {
    let k = run_key().map_err(|_| "无法打开 Windows 启动设置，请检查账户权限。")?;
    if enable {
        k.set_value(
            NAME,
            &format!("\"{}\" --tray", std::env::current_exe().unwrap().display()),
        )
    } else if startup() {
        k.delete_value(NAME)
    } else {
        Ok(())
    }
    .map_err(|_| "没能更改登录时自动启动的设置，请检查账户权限。".into())
}
#[link(name = "wininet")]
extern "system" {
    fn InternetSetOptionW(
        h: *mut std::ffi::c_void,
        option: u32,
        value: *mut std::ffi::c_void,
        len: u32,
    ) -> i32;
}
fn notify() {
    unsafe {
        for flag in [39, 37] {
            InternetSetOptionW(null_mut(), flag, null_mut(), 0);
        }
    }
}
fn proxy_key() -> R<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ | KEY_SET_VALUE,
        )
        .map_err(|_| "无法访问系统代理设置".into())
}
pub const LOCAL: &str = "127.0.0.1:17897";
#[derive(Serialize, Deserialize, PartialEq, Clone, Default)]
pub struct Original {
    enabled: u32,
    server: Option<String>,
    pac: String,
}
impl Original {
    pub fn read() -> R<Self> {
        let k = proxy_key()?;
        let get = |name: &str| -> R<Option<String>> {
            match k.get_value(name) {
                Ok(v) => Ok(Some(v)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                _ => Err("读不懂 Windows 当前的代理设置，暂时不做改动。".into()),
            }
        };
        let enabled = match k.get_value("ProxyEnable") {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            _ => return Err("无法判断 Windows 是否正在使用代理，请检查网络设置。".into()),
        };
        Ok(Self {
            enabled,
            server: get("ProxyServer")?,
            pac: get("AutoConfigURL")?.unwrap_or_default(),
        })
    }
    pub fn owned(&self) -> bool {
        self.enabled == 1 && self.server.as_deref() == Some(LOCAL)
    }
    pub fn upstream(&self) -> R<Option<u16>> {
        if !self.pac.is_empty() {
            return Err("Windows 正在用自动配置脚本。Guardian 只能测速，不会改动这项设置。".into());
        }
        if self.enabled == 0 {
            return Ok(None);
        }
        self.server
            .as_deref()
            .and_then(|s| {
                s.strip_prefix("127.0.0.1:")
                    .or_else(|| s.strip_prefix("localhost:"))
            })
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&p| p > 0 && p != 17897)
            .map(Some)
            .ok_or_else(|| {
                "当前的代理设置不能安全替换，请先关闭其他代理软件，或联系网络管理员。".into()
            })
    }
    fn set(&self) -> R<()> {
        let k = proxy_key()?;
        if self.enabled == 0 {
            k.set_value("ProxyEnable", &0u32)
                .map_err(|_| "没能换回原来的网络，请检查 Windows 的代理设置。")?
        }
        if let Some(ref s) = self.server {
            k.set_value("ProxyServer", s)
                .map_err(|_| "Windows 不允许更改代理地址，请检查账户权限。")?
        } else {
            let _ = k.delete_value("ProxyServer");
        }
        if self.enabled != 0 {
            k.set_value("ProxyEnable", &self.enabled)
                .map_err(|_| "Windows 没能开启代理，请检查账户权限。")?
        }
        notify();
        Ok(())
    }
    pub fn take(&self) -> R<()> {
        self.upstream()?;
        if Self::read()? != *self {
            return Err("其他程序刚改了网络设置，请检查后重新开启网络管理。".into());
        }
        save(
            "restore.dat",
            &crypt(&serde_json::to_vec(self).unwrap(), true)?,
        )?;
        Command::new(std::env::current_exe().unwrap())
            .args(["--watch", &std::process::id().to_string()])
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|_| "不能保证退出后换回原来的网络，已取消这次更改。")?;
        let r = Self {
            enabled: 1,
            server: Some(LOCAL.into()),
            pac: String::new(),
        }
        .set();
        if r.is_err() {
            let _ = self.set();
        }
        r
    }
}
pub fn previous() -> R<Original> {
    let path = root().join("restore.dat");
    let cur = Original::read()?;
    if cur.owned() {
        let data =
            fs::read(&path).map_err(|_| "找不到原来的代理设置，请检查 Windows 的代理页面。")?;
        let old: Original = serde_json::from_slice(&crypt(&data, false)?)
            .map_err(|_| "原来的网络设置备份已损坏，请在 Windows 里手动检查代理。")?;
        return Ok(old);
    }
    Ok(cur)
}
pub fn restore() -> R<()> {
    let path = root().join("restore.dat");
    if !path.exists() {
        return Ok(());
    }
    if Original::read()?.owned() {
        let old = previous()?;
        if Original::read()?.owned() {
            old.set()?
        }
    }
    let _ = fs::remove_file(path);
    Ok(())
}
pub fn watch(pid: u32) {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(0x100000, 0, pid);
        if !h.is_null() {
            while WaitForSingleObject(h, 1500) == WAIT_TIMEOUT {
                if !root().join("restore.dat").exists() {
                    CloseHandle(h);
                    return;
                }
            }
            CloseHandle(h);
        }
        if let Ok(Some(_guard)) = instance(&root()) {
            let _ = restore();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted() {
        let b = crypt(b"test-only", true).unwrap();
        assert_ne!(b, b"test-only");
        assert_eq!(crypt(&b, false).unwrap(), b"test-only")
    }
    #[test]
    fn refuse_loop() {
        let mut p = Original {
            enabled: 1,
            server: Some(LOCAL.into()),
            pac: String::new(),
        };
        assert!(p.upstream().is_err());
        p.server = Some("127.0.0.1:8080".into());
        assert_eq!(p.upstream().unwrap(), Some(8080));
        p.pac = "pac".into();
        assert!(p.upstream().is_err())
    }
}

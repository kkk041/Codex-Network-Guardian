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
pub fn watched_apps() -> Option<std::collections::HashMap<u32, &'static str>> {
    let mut apps = std::collections::HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut p = PROCESSENTRY32W::default();
        p.dwSize = std::mem::size_of_val(&p) as u32;
        let mut ok = Process32FirstW(snap, &mut p);
        while ok != 0 {
            let n = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
            if let Some(name) =
                crate::diagnostics::app(&String::from_utf16_lossy(&p.szExeFile[..n]))
            {
                apps.insert(p.th32ProcessID, name);
            }
            ok = Process32NextW(snap, &mut p)
        }
        CloseHandle(snap);
        Some(apps)
    }
}
pub fn codex_path() -> R<PathBuf> {
    let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or("找不到 Windows 目录。")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let output=Command::new(shell).creation_flags(0x08000000)
        .args(["-NoLogo","-NoProfile","-NonInteractive","-Command",
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); Get-AppxPackage -Name OpenAI.Codex | Where-Object PackageFamilyName -eq 'OpenAI.Codex_2p2nqsd0c76g0' | Select-Object -First 1 -ExpandProperty InstallLocation"])
        .output().map_err(|_|"无法查询 Codex 安装位置。")?;
    let root = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let exe = root.join(r"app\ChatGPT.exe");
    if output.status.success()
        && root.is_absolute()
        && exe.is_file()
        && root.join(r"app\resources\codex.exe").is_file()
    {
        Ok(exe)
    } else {
        Err("没找到支持的 Codex 商店版，请检查安装。".into())
    }
}
fn codex_command(exe: PathBuf) -> Command {
    let mut cmd = Command::new(&exe);
    let addr = format!("http://{LOCAL}");
    cmd.current_dir(exe.parent().unwrap())
        .env("HTTPS_PROXY", &addr)
        .env("HTTP_PROXY", &addr)
        .env("ALL_PROXY", &addr)
        .env("NO_PROXY", "127.0.0.1,localhost,::1");
    cmd
}
pub fn launch_codex(exe: PathBuf) -> R<()> {
    let apps = watched_apps().ok_or("无法检查 Codex 是否正在运行。")?;
    if apps
        .values()
        .any(|&name| matches!(name, "desktop" | "codex"))
    {
        return Err("Codex 已在运行，现有会话不会被重启。".into());
    }
    codex_command(exe)
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法启动 Codex，请检查商店版的安装和权限。".into())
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
pub const PORT: u16 = 17897;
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
        self.enabled == 1 && self.server.as_deref() == Some(LOCAL) && self.pac.is_empty()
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
            .filter(|&p| p > 0 && p != PORT)
            .map(Some)
            .ok_or_else(|| {
                "当前代理不是可替换的本机地址，已保留原设置。请检查 Windows 代理或联系网络管理员。"
                    .into()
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
    fn safe_restore(&self, listening: impl FnOnce(u16) -> bool) -> R<(Self, bool)> {
        let stale = self.upstream()?.is_some_and(|port| !listening(port));
        let mut target = self.clone();
        if stale {
            target.enabled = 0;
        }
        Ok((target, stale))
    }
}
pub fn listening(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], port).into(),
        std::time::Duration::from_millis(400),
    )
    .is_ok()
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
pub fn restore() -> R<&'static str> {
    let path = root().join("restore.dat");
    if !path.exists() {
        return Ok("没有需要还原的代理设置。");
    }
    if Original::read()?.owned() {
        let old = previous()?;
        let (target, stale) = old.safe_restore(listening)?;
        if stale {
            save(
                "previous-offline.dat",
                &crypt(&serde_json::to_vec(&old).unwrap(), true)?,
            )?;
        }
        if Original::read()?.owned() {
            target.set()?;
            if Original::read()? != target {
                return Err("Windows 代理设置有变动，请到连接检查里确认。".into());
            }
            let _ = fs::remove_file(path);
            return Ok(if stale {
                "原来的代理端口已关闭，已关掉系统代理并保留加密备份。需要代理的网站可能打不开。"
            } else {
                "已换回原来的网络。"
            });
        }
    }
    let _ = fs::remove_file(path);
    Ok("Windows 已改用其他设置，Guardian 没有覆盖它。")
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
    fn stale_proxy_is_not_reenabled() {
        let original = Original {
            enabled: 1,
            server: Some("127.0.0.1:7897".into()),
            pac: String::new(),
        };
        let (safe, stale) = original
            .safe_restore(|p| {
                assert_eq!(p, 7897);
                false
            })
            .unwrap();
        assert!(stale);
        assert_eq!(safe.enabled, 0);
        assert_eq!(original.enabled, 1);
        assert!(original.safe_restore(|_| true).unwrap().0 == original);
        assert!(!safe.safe_restore(|_| panic!()).unwrap().1);
    }
    #[test]
    fn launch_only_sets_child_environment() {
        let prior = std::env::var_os("HTTPS_PROXY");
        let cmd = codex_command(PathBuf::from(r"C:\app\ChatGPT.exe"));
        let vars: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
            .collect();
        for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            assert_eq!(vars[name], format!("http://{LOCAL}"));
        }
        assert_eq!(vars["NO_PROXY"], "127.0.0.1,localhost,::1");
        assert_eq!(std::env::var_os("HTTPS_PROXY"), prior);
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

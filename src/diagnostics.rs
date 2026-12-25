use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    mem::size_of,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};
use windows_sys::Win32::{Foundation::ERROR_INSUFFICIENT_BUFFER, NetworkManagement::IpHelper::*};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ},
    RegKey,
};

pub fn app(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "codex.exe" => Some("codex"),
        "chatgpt.exe" => Some("desktop"),
        "cc-switch.exe" | "cc_switch.exe" | "ccswitch.exe" | "cc switch.exe" => Some("switch"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Row {
    local: SocketAddr,
    remote: SocketAddr,
    state: u32,
    pid: u32,
}
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}
impl From<MIB_TCPROW_OWNER_PID> for Row {
    fn from(r: MIB_TCPROW_OWNER_PID) -> Self {
        let addr = |a: u32, p| SocketAddr::new(IpAddr::from(a.to_ne_bytes()), port(p));
        Self {
            local: addr(r.dwLocalAddr, r.dwLocalPort),
            remote: addr(r.dwRemoteAddr, r.dwRemotePort),
            state: r.dwState,
            pid: r.dwOwningPid,
        }
    }
}
impl From<MIB_TCP6ROW_OWNER_PID> for Row {
    fn from(r: MIB_TCP6ROW_OWNER_PID) -> Self {
        Self {
            local: SocketAddr::new(r.ucLocalAddr.into(), port(r.dwLocalPort)),
            remote: SocketAddr::new(r.ucRemoteAddr.into(), port(r.dwRemotePort)),
            state: r.dwState,
            pid: r.dwOwningPid,
        }
    }
}
fn tcp_rows(v6: bool) -> Option<Vec<Row>> {
    let mut bytes = 0u32;
    for _ in 0..4 {
        if bytes > 32 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u32; (bytes as usize).div_ceil(4)];
        let ptr = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        let result = unsafe {
            GetExtendedTcpTable(
                ptr,
                &mut bytes,
                0,
                if v6 { 23 } else { 2 },
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result != 0 {
            return None;
        }
        let count = *buf.first()? as usize;
        // Both Windows tables start with a DWORD count and DWORD-aligned integer rows.
        macro_rules! decode {
            ($ty:ty) => {{
                if count > (buf.len() - 1) * 4 / size_of::<$ty>() {
                    return None;
                }
                let rows =
                    unsafe { std::slice::from_raw_parts(buf[1..].as_ptr().cast::<$ty>(), count) };
                Some(rows.iter().copied().map(Row::from).collect())
            }};
        }
        return if v6 {
            decode!(MIB_TCP6ROW_OWNER_PID)
        } else {
            decode!(MIB_TCPROW_OWNER_PID)
        };
    }
    None
}

#[derive(Default)]
struct Proxy {
    endpoints: BTreeSet<SocketAddr>,
    unresolved: bool,
    pac: bool,
}
impl Proxy {
    fn parse(server: &str, pac: bool) -> Self {
        let mut config = Self {
            pac,
            ..Default::default()
        };
        for part in server.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let value = part
                .split_once('=')
                .filter(|(k, _)| {
                    matches!(
                        k.trim().to_ascii_lowercase().as_str(),
                        "http" | "https" | "socks" | "socks4" | "socks5" | "ftp"
                    )
                })
                .map_or(part, |(_, v)| v)
                .trim();
            let value = value
                .split_once("://")
                .map_or(value, |(_, v)| v)
                .trim_end_matches('/');
            let value = value.rsplit('@').next().unwrap_or_default();
            if let Some((h, p)) = value.rsplit_once(':') {
                if h.eq_ignore_ascii_case("localhost") {
                    if let Some(p) = p.parse::<u16>().ok().filter(|&p| p != 0) {
                        config.endpoints.extend([
                            SocketAddr::from(([127, 0, 0, 1], p)),
                            SocketAddr::from(([0u16, 0, 0, 0, 0, 0, 0, 1], p)),
                        ]);
                        continue;
                    }
                }
            }
            match value.parse::<SocketAddr>() {
                Ok(a) if a.port() != 0 && !a.ip().is_unspecified() => {
                    config.endpoints.insert(a);
                }
                _ => config.unresolved = true,
            }
        }
        config
    }
    fn read() -> Option<Self> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(
                r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
                KEY_READ,
            )
            .ok()?;
        let pac = key
            .get_value::<String, _>("AutoConfigURL")
            .is_ok_and(|s| !s.trim().is_empty());
        let enabled = match key.get_value::<u32, _>("ProxyEnable") {
            Ok(v) => v != 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return None,
        };
        let server: String = if enabled {
            key.get_value("ProxyServer").ok()?
        } else {
            String::new()
        };
        if enabled && server.trim().is_empty() {
            return None;
        }
        Some(Self::parse(&server, pac))
    }
}
fn inspect(
    rows: &[Row],
    apps: &HashMap<u32, &str>,
    entry_port: u16,
    pid: Option<u32>,
    proxy: Option<&Proxy>,
) -> Value {
    let listeners: HashMap<_, _> = rows
        .iter()
        .filter(|r| r.state == MIB_TCP_STATE_LISTEN as u32)
        .map(|r| (r.local, r.pid))
        .collect();
    let owner = |a: SocketAddr| {
        let any = if a.is_ipv4() {
            IpAddr::from([0u8; 4])
        } else {
            IpAddr::from([0u8; 16])
        };
        listeners
            .get(&a)
            .or_else(|| listeners.get(&SocketAddr::new(any, a.port())))
            .copied()
    };
    let entry_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, entry_port));
    let entry = pid.is_some() && owner(entry_addr) == pid;
    let mut result = json!({"entry":entry,"viaSwitch":false});
    let mut ports = BTreeSet::new();
    let mut others = BTreeSet::new();
    let mut sources = vec![];
    let mut codex = BTreeSet::new();
    let mut core = BTreeSet::new();
    for r in rows
        .iter()
        .filter(|r| r.state == MIB_TCP_STATE_ESTAB as u32)
    {
        let a = r.remote;
        let p = a.port();
        let local = a.ip().is_loopback();
        let dest = local.then(|| owner(a)).flatten();
        let configured = proxy.is_some_and(|c| c.endpoints.contains(&a));
        let from_codex = apps.get(&r.pid) == Some(&"codex");
        if configured && !(entry && a == entry_addr) && (!local || dest.is_some() && dest != pid) {
            if from_codex {
                codex.insert(p);
            }
            if Some(r.pid) == pid {
                core.insert(p);
            }
        }
        if !from_codex || !local {
            continue;
        }
        let switch = dest.and_then(|id| apps.get(&id)) == Some(&"switch");
        if switch {
            result["viaSwitch"] = json!(true);
        }
        if entry && a == entry_addr && r.local.ip() == Ipv4Addr::LOCALHOST {
            sources.push(r.local.port());
        }
        if (entry && a == entry_addr) || switch || configured && dest.is_some() {
            ports.insert(p);
        } else if dest.is_some_and(|id| id != r.pid && Some(id) != pid) {
            others.insert(p);
        }
    }
    if let Some(c) = proxy {
        let configured: BTreeSet<_> = c.endpoints.iter().map(SocketAddr::port).collect();
        let listening: BTreeSet<_> = c
            .endpoints
            .iter()
            .filter(|a| a.ip().is_loopback() && owner(**a).is_some())
            .map(SocketAddr::port)
            .collect();
        result["proxy"] = json!({"configured":configured,"listening":listening,"codex":codex,"core":core,"pac":c.pac,"unresolved":c.unresolved,"guardian":entry && c.endpoints.contains(&entry_addr)});
    }
    result["ports"] = json!(ports);
    result["otherLocal"] = json!(others);
    result["sources"] = json!(sources);
    result
}
pub fn snapshot(
    apps: Option<&HashMap<u32, &'static str>>,
    entry_port: u16,
    pid: Option<u32>,
) -> Value {
    let (Some(apps), Some(mut rows)) = (apps, tcp_rows(false)) else {
        return json!({});
    };
    let v6 = tcp_rows(true);
    let ipv6 = v6.is_some();
    rows.extend(v6.unwrap_or_default());
    let mut v = inspect(&rows, apps, entry_port, pid, Proxy::read().as_ref());
    v["ipv6"] = json!(ipv6);
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    fn listen(pid: u32, addr: &str) -> Row {
        Row {
            pid,
            state: 2,
            local: addr.parse().unwrap(),
            remote: "0.0.0.0:0".parse().unwrap(),
        }
    }
    fn connect(pid: u32, addr: &str) -> Row {
        Row {
            pid,
            state: 5,
            local: "127.0.0.1:51700".parse().unwrap(),
            remote: addr.parse().unwrap(),
        }
    }
    #[test]
    fn only_known_endpoints_and_real_owners() {
        let apps = HashMap::from([(1, "browser"), (2, "codex"), (3, "switch")]);
        let rows = [
            listen(9, "127.0.0.1:17897"),
            listen(3, "127.0.0.1:15721"),
            connect(1, "127.0.0.1:17897"),
            connect(2, "127.0.0.1:15721"),
            connect(3, "127.0.0.1:9200"),
        ];
        let v = inspect(&rows, &apps, 17897, Some(9), None);
        assert_eq!(v["sources"], json!([]));
        assert_eq!(v["entry"], true);
        assert_eq!(v["ports"], json!([15721]));
        assert_eq!(v["viaSwitch"], true);
        assert_eq!(
            inspect(&rows[..3], &apps, 17897, Some(9), None)["viaSwitch"],
            false
        );
        assert_eq!(app("chrome.exe"), None);
        assert_eq!(inspect(&rows, &apps, 17897, Some(8), None)["entry"], false);
    }
    #[test]
    fn configured_listening_and_used_are_separate() {
        let apps = HashMap::from([(2, "codex")]);
        let cfg=Proxy::parse("http=localhost:3128;https=127.0.0.1:24444;socks=socks5://[::1]:10808;ftp=private.invalid:88",true);
        let rows = [
            listen(7, "0.0.0.0:24444"),
            listen(6, "[::1]:10808"),
            listen(4, "127.0.0.1:3000"),
            connect(2, "127.0.0.1:3000"),
            connect(1, "127.0.0.1:24444"),
            connect(2, "127.0.0.1:3128"),
            connect(2, "127.0.0.1:24444"),
            connect(9, "[::1]:10808"),
        ];
        let check = |n| inspect(&rows[..n], &apps, 17897, Some(9), Some(&cfg));
        let v = check(6);
        assert_eq!(v["proxy"]["configured"], json!([3128, 10808, 24444]));
        assert_eq!(v["proxy"]["listening"], json!([10808, 24444]));
        assert_eq!(v["proxy"]["codex"], json!([]));
        assert_eq!(v["proxy"]["pac"], true);
        assert_eq!(v["proxy"]["unresolved"], true);
        assert_eq!(v["otherLocal"], json!([3000]));
        assert!(!v.to_string().contains("private.invalid"));
        assert_eq!(check(8)["proxy"]["codex"], json!([24444]));
        assert_eq!(check(8)["proxy"]["core"], json!([10808]));
    }
    #[test]
    fn remote_proxy_needs_exact_connection_and_no_local_listener() {
        let cfg = Proxy::parse(
            "https=http://user:p=a@192.0.2.3:8443;other=127.0.0.1:5000",
            false,
        );
        let apps = HashMap::from([(2, "codex")]);
        let rows = [connect(2, "192.0.2.4:8443"), connect(2, "192.0.2.3:8443")];
        let check = |n| inspect(&rows[..n], &apps, 17897, Some(9), Some(&cfg));
        assert_eq!(check(1)["proxy"]["codex"], json!([]));
        let v = check(2);
        assert_eq!(v["proxy"]["codex"], json!([8443]));
        assert_eq!(v["proxy"]["listening"], json!([]));
        assert_eq!(v["proxy"]["unresolved"], true);
        assert!(!v.to_string().contains("user"));
    }
    #[test]
    fn same_port_different_address_does_not_match() {
        let apps = HashMap::from([(2, "codex")]);
        let cfg = Proxy::parse("127.0.0.2:4000", false);
        let rows = [listen(5, "127.0.0.1:4000"), connect(2, "127.0.0.1:4000")];
        let v = inspect(&rows, &apps, 17897, Some(9), Some(&cfg));
        assert_eq!(v["proxy"]["listening"], json!([]));
        assert_eq!(v["proxy"]["codex"], json!([]));
    }
    #[test]
    fn local_tcp_table_identifies_listener() {
        for addr in ["127.0.0.1:0", "[::1]:0"] {
            let socket = std::net::TcpListener::bind(addr).unwrap();
            let a = socket.local_addr().unwrap();
            assert!(tcp_rows(a.is_ipv6())
                .unwrap()
                .iter()
                .any(|r| r.pid == std::process::id() && r.local == a));
        }
    }
}

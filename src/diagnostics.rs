use crate::win::{self, Original};
use serde_json::{json, Value};
use std::{collections::HashMap, mem::size_of, net::Ipv4Addr};
use windows_sys::Win32::{Foundation::ERROR_INSUFFICIENT_BUFFER, NetworkManagement::IpHelper::*};

pub fn app(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "codex.exe" => Some("codex"),
        "cc-switch.exe" | "cc_switch.exe" | "ccswitch.exe" | "cc switch.exe" => Some("switch"),
        _ => None,
    }
}

fn tcp_rows() -> Option<Vec<MIB_TCPROW_OWNER_PID>> {
    // Windows returns a DWORD count followed by DWORD-aligned rows. The table
    // can grow between calls; discard incomplete snapshots rather than guess.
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
        let result =
            unsafe { GetExtendedTcpTable(ptr, &mut bytes, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0) };
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result != 0 {
            return None;
        }
        let count = *buf.first()? as usize;
        if count > (buf.len() - 1) * 4 / size_of::<MIB_TCPROW_OWNER_PID>() {
            return None;
        }
        return Some(
            unsafe {
                std::slice::from_raw_parts(buf[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(), count)
            }
            .to_vec(),
        );
    }
    None
}

fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}
fn loopback(raw: u32) -> bool {
    Ipv4Addr::from(raw.to_ne_bytes()).is_loopback()
}

fn inspect(
    rows: &[MIB_TCPROW_OWNER_PID],
    apps: &HashMap<u32, &str>,
    old: Option<u16>,
    pid: Option<u32>,
) -> Value {
    let listeners: HashMap<_, _> = rows
        .iter()
        .filter(|r| {
            r.dwState == MIB_TCP_STATE_LISTEN as u32
                && (loopback(r.dwLocalAddr) || r.dwLocalAddr == 0)
        })
        .map(|r| (port(r.dwLocalPort), r.dwOwningPid))
        .collect();
    let entry = pid.is_some_and(|id| listeners.get(&win::PORT) == Some(&id));
    let mut result = json!({"entry":entry,"oldListening":old.map(|p|listeners.contains_key(&p)),"viaSwitch":false});
    let mut ports = vec![];
    for row in rows {
        if row.dwState != MIB_TCP_STATE_ESTAB as u32 || !loopback(row.dwRemoteAddr) {
            continue;
        }
        let p = port(row.dwRemotePort);
        let to_switch = listeners.get(&p).and_then(|id| apps.get(id)) == Some(&"switch");
        let from_codex = apps.get(&row.dwOwningPid) == Some(&"codex");
        if to_switch && from_codex {
            result["viaSwitch"] = json!(true);
        }
        if from_codex
            && (Some(p) == old || p == win::PORT || p == 7897 || to_switch)
            && !ports.contains(&p)
        {
            ports.push(p);
        }
    }
    ports.sort_unstable();
    result["ports"] = json!(ports);
    result
}
pub fn snapshot(
    apps: Option<&HashMap<u32, &'static str>>,
    before: Option<&Original>,
    pid: Option<u32>,
) -> Value {
    let cur = Original::read().ok();
    let mode = cur.as_ref().map(Original::mode).unwrap_or("unknown");
    let old = cur
        .as_ref()
        .filter(|p| !p.owned())
        .or(before)
        .and_then(|p| p.upstream().ok().flatten());
    let mut v = apps
        .and_then(|apps| tcp_rows().map(|rows| inspect(&rows, apps, old, pid)))
        .unwrap_or_else(|| json!({}));
    // A dual-stack listener bound to :: can be absent from the IPv4 table.
    if v["oldListening"] == false {
        if let Some(p) = old {
            v["oldListening"] = json!(win::listening(p));
        }
    }
    v["mode"] = json!(mode);
    v["old"] = json!(old);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_endpoints_and_real_owners() {
        let apps = HashMap::from([(1, "browser"), (2, "codex"), (3, "switch")]);
        let local = u32::from_ne_bytes([127, 0, 0, 1]);
        let connect = |pid, p: u16| MIB_TCPROW_OWNER_PID {
            dwState: 5,
            dwRemoteAddr: local,
            dwRemotePort: p.to_be() as u32,
            dwOwningPid: pid,
            ..Default::default()
        };
        let listen = |pid, p: u16| MIB_TCPROW_OWNER_PID {
            dwState: 2,
            dwLocalAddr: local,
            dwLocalPort: p.to_be() as u32,
            dwOwningPid: pid,
            ..Default::default()
        };
        let rows = [
            listen(9, win::PORT),
            listen(3, 15721),
            connect(1, win::PORT),
            connect(2, 15721),
            connect(3, 7897),
            connect(3, 443),
            connect(1, 51000),
        ];
        let v = inspect(&rows, &apps, Some(7897), Some(9));
        assert_eq!(v["entry"], true);
        assert_eq!(v["ports"], json!([15721]));
        assert_eq!(v["viaSwitch"], true);
        assert_eq!(
            inspect(
                &[listen(3, 15721), connect(3, 7897)],
                &apps,
                Some(7897),
                Some(9)
            )["viaSwitch"],
            false
        );
        assert_eq!(app("chrome.exe"), None);
        assert_eq!(v["oldListening"], false);
        assert_eq!(inspect(&rows, &apps, None, Some(8))["entry"], false);
    }
    #[test]
    fn local_tcp_table_identifies_listener() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p = socket.local_addr().unwrap().port();
        assert!(tcp_rows()
            .unwrap()
            .iter()
            .any(|r| r.dwOwningPid == std::process::id()
                && port(r.dwLocalPort) == p
                && loopback(r.dwLocalAddr)));
    }
}

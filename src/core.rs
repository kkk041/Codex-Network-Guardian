use crate::{provider::Target, sub::R, win};
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};
use windows_sys::Win32::{Foundation::*, System::JobObjects::*};

#[derive(Clone, Copy)]
pub struct Probe {
    pub ms: u64,
    pub status: u16,
}

impl Probe {
    pub fn backoff(self) -> bool {
        backoff(self.status)
    }
}
pub fn backoff(status: u16) -> bool {
    matches!(status, 429 | 500..=599)
}
pub fn path() -> Option<PathBuf> {
    let local = std::env::current_exe().ok()?.with_file_name("mihomo.exe");
    let configured = std::env::var_os("CNG_MIHOMO_PATH").map(PathBuf::from);
    std::iter::once(local)
        .chain(configured.filter(|p| p.is_absolute()))
        .find(|p| p.is_file())
        .or_else(win::verge_core)
}
fn free() -> R<TcpListener> {
    TcpListener::bind("127.0.0.1:0").map_err(|_| "电脑上没有空闲端口，请稍后再试。".into())
}
#[derive(Clone)]
pub struct Api {
    client: Client,
    base: String,
    key: String,
    probe_addr: String,
    entry_addr: String,
}
#[derive(Default, Debug, PartialEq)]
pub struct Traffic {
    pub busy: usize,
    pub confirmed: Vec<usize>,
    pub flows: Vec<(String, u64, u64)>,
}
fn number(v: &Value) -> Option<u16> {
    v.as_u64()
        .and_then(|x| x.try_into().ok())
        .or_else(|| v.as_str()?.parse().ok())
}
fn summarize(v: &Value, sources: &Value, target: Option<&Target>) -> Option<Traffic> {
    let rows = v.get("connections")?;
    let mut traffic = Traffic::default();
    if rows.is_null() {
        return Some(traffic);
    }
    for row in rows.as_array()? {
        let meta = row.get("metadata")?.as_object()?;
        if meta.get("sourceIP").and_then(Value::as_str) == Some("127.0.0.2")
            || meta.get("inboundName").and_then(Value::as_str) == Some("probe")
            || meta
                .get("inboundUser")
                .and_then(Value::as_str)
                .is_some_and(|u| !u.is_empty())
        {
            continue;
        }
        let chain = row["chains"].as_array()?;
        if !chain.iter().any(|x| x == "Guard") {
            continue;
        }
        traffic.busy += 1;
        if let (Some(id), Some(up), Some(down)) = (
            row["id"].as_str().filter(|s| !s.is_empty()),
            row["upload"].as_u64(),
            row["download"].as_u64(),
        ) {
            traffic.flows.push((id.to_owned(), up, down));
        }
        let Some(t) = target else { continue };
        let m = &row["metadata"];
        let Some(port) = number(&m["sourcePort"]) else {
            continue;
        };
        if m["network"] != "tcp"
            || m["sourceIP"] != "127.0.0.1"
            || port == 0
            || !sources
                .as_array()
                .is_some_and(|ports| ports.iter().any(|p| p == port))
            || number(&m["destinationPort"]) != Some(t.port)
        {
            continue;
        }
        let host = m["host"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| m["destinationIP"].as_str())
            .unwrap_or_default();
        if !host.trim_end_matches('.').eq_ignore_ascii_case(&t.host) {
            continue;
        }
        if let Some(id) = chain
            .iter()
            .find_map(|x| x.as_str()?.strip_prefix('N')?.parse::<usize>().ok())
        {
            traffic.confirmed.push(id);
        }
    }
    traffic.flows.sort_unstable();
    Some(traffic)
}
impl Api {
    fn get(&self, path: &str) -> reqwest::blocking::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.key)
    }
    pub fn select(&self, id: &str) -> R<()> {
        let ok = self
            .client
            .put(format!("{}/proxies/Guard", self.base))
            .bearer_auth(&self.key)
            .json(&json!({"name":id}))
            .send()
            .is_ok_and(|v| v.status().is_success());
        if ok && self.selected().as_deref() == Some(id) {
            Ok(())
        } else {
            Err("没能换到新线路，正在重试。".into())
        }
    }
    pub fn selected(&self) -> Option<String> {
        Some(
            self.get("/proxies/Guard")
                .send()
                .ok()?
                .json::<Value>()
                .ok()?["now"]
                .as_str()?
                .into(),
        )
    }
    pub fn connections(&self, sources: &Value, target: Option<&Target>) -> Option<Traffic> {
        let v = self
            .get("/connections")
            .timeout(Duration::from_millis(900))
            .send()
            .ok()?
            .error_for_status()
            .ok()?
            .json::<Value>()
            .ok()?;
        summarize(&v, sources, target)
    }
    fn delay(&self, id: &str, url: &str) -> Option<Probe> {
        let proxy = reqwest::Proxy::all(&self.probe_addr)
            .ok()?
            .basic_auth(id, &self.key);
        let client = Client::builder()
            .no_proxy()
            .proxy(proxy)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        let start = std::time::Instant::now();
        let resp = client.get(url).send().ok()?;
        Some(Probe {
            status: resp.status().as_u16(),
            ms: (start.elapsed().as_millis() as u64).max(1),
        })
    }
    fn entry_get(&self, url: &str) -> Option<reqwest::blocking::Response> {
        Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(&self.entry_addr).ok()?)
            .local_address(std::net::IpAddr::from([127, 0, 0, 2]))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(7))
            .build()
            .ok()?
            .get(url)
            .send()
            .ok()
    }
    pub fn check_entry(&self, id: &str, target: &Target) -> Option<u16> {
        let status = self.entry_get(&target.url)?.status().as_u16();
        (self.selected().as_deref() == Some(id)).then_some(status)
    }
    pub fn probe(&self, id: &str, target: &Target) -> Option<Probe> {
        self.delay(id, &target.url)
    }
}
pub struct Kernel {
    child: Child,
    job: usize,
    pub api: Api,
}
impl Drop for Kernel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe {
            CloseHandle(self.job as _);
        }
    }
}
pub fn config(nodes: Vec<Value>, process: &str) -> Value {
    let mut choices: Vec<Value> = nodes.iter().map(|n| n["name"].clone()).collect();
    choices.insert(0, json!("REJECT"));
    // Local relays must remain local, even when the caller is Codex. A relay
    // shared by several tools cannot be attributed to Codex by its name alone.
    let rules = [
        "DOMAIN-SUFFIX,localhost,DIRECT".to_owned(),
        "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve".into(),
        "IP-CIDR,::1/128,DIRECT,no-resolve".into(),
        format!("PROCESS-NAME,{process},Guard"),
        "MATCH,DIRECT".into(),
    ];
    json!({"bind-address":"127.0.0.1","allow-lan":false,"mode":"rule","log-level":"silent","find-process-mode":"always","ipv6":true,
        "profile":{"store-selected":false},"proxies":nodes,
        "proxy-groups":[{"name":"Guard","type":"select","proxies":choices}],"rules":rules})
}
impl Kernel {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn start(mut cfg: Value, addr: &str, dir: PathBuf) -> R<Self> {
        let exe = path().ok_or("找不到 mihomo.exe，请把完整压缩包解压到同一个文件夹。")?;
        let port = TcpListener::bind(addr)
            .map_err(|_| "17897 端口被占用，尚未更改网络。请检查是否重复启动。")?;
        let control = free()?;
        let probe = free()?;
        let api = Api {
            base: format!("http://{}", control.local_addr().unwrap()),
            probe_addr: format!("http://{}", probe.local_addr().unwrap()),
            entry_addr: format!("http://{addr}"),
            key: uuid::Uuid::new_v4().simple().to_string(),
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(6))
                .build()
                .map_err(|_| "暂时无法连接代理组件，请重新打开程序。")?,
        };
        let mut users = vec![];
        let mut rules = vec![];
        for id in cfg["proxy-groups"][0]["proxies"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .filter_map(Value::as_str)
        {
            users.push(json!({"username":id,"password":api.key}));
            rules.push(json!(format!("AND,((IN-NAME,probe),(IN-USER,{id})),{id}")));
        }
        rules.push(json!("IN-NAME,probe,REJECT"));
        // Use the real mixed listener and the selected groups, not a node ID.
        rules.push(json!("SRC-IP-CIDR,127.0.0.2/32,Guard"));
        rules.extend(cfg["rules"].as_array().unwrap().iter().cloned());
        cfg["rules"] = json!(rules);
        cfg["listeners"] = json!([{"name":"probe","type":"http","listen":"127.0.0.1","port":probe.local_addr().unwrap().port(),"users":users}]);
        cfg["mixed-port"] = json!(port.local_addr().unwrap().port());
        cfg["external-controller"] = json!(control.local_addr().unwrap().to_string());
        cfg["secret"] = json!(&api.key);
        std::fs::create_dir_all(&dir)
            .map_err(|_| "无法创建工作文件夹，请检查磁盘空间和写入权限。")?;
        let mut cmd = Command::new(exe);
        cmd.arg("-d")
            .arg(&dir)
            .args(["-f", "-"])
            .current_dir(&dir)
            .creation_flags(0x08000000)
            .env_remove("ALL_PROXY")
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        drop((port, control, probe));
        let child = cmd
            .spawn()
            .map_err(|_| "打不开 mihomo.exe，请检查文件是否完整。")?;
        let mut k = Self { child, job: 0, api };
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err("Windows 无法管理代理组件，请重新打开程序。".into());
            }
            k.job = h as usize;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(h, k.child.as_raw_handle()) == 0
            {
                return Err("无法确保代理组件随程序一起退出，已停止启动。".into());
            }
        }
        k.child
            .stdin
            .take()
            .unwrap()
            .write_all(cfg.to_string().as_bytes())
            .map_err(|_| "代理组件没有收到线路设置，请重试。")?;
        for _ in 0..60 {
            thread::sleep(Duration::from_millis(80));
            if !k.alive() {
                return Err("代理组件无法使用这份配置，请检查订阅格式或刚添加的规则。".into());
            }
            if k.api.selected().is_some() && TcpStream::connect(addr).is_ok() {
                return Ok(k);
            }
        }
        Err("代理组件启动超时，请检查 17897 端口和 mihomo.exe 版本。".into())
    }
    pub fn run(cfg: Value) -> R<Self> {
        Self::start(cfg, win::LOCAL, win::root().join("core"))
    }
    pub fn validate(cfg: Value, check: usize, target: Option<&Target>) -> R<()> {
        let addr = free()?.local_addr().unwrap().to_string();
        let k = Self::start(cfg, &addr, win::root().join("check"))?;
        if check > 0 {
            let target = target
                .filter(|t| t.public_dns())
                .ok_or("无法确认供应商公网地址，保留原来的线路。")?;
            let (tx, rx) = std::sync::mpsc::channel();
            for offset in 0..check.min(6) {
                let api = k.api.clone();
                let tx = tx.clone();
                let target = target.clone();
                thread::spawn(move || {
                    let id = format!("N{}", offset * check / check.min(6));
                    let _ = tx.send(api.probe(&id, &target).is_some_and(|p| !p.backoff()));
                });
            }
            drop(tx);
            if !rx.into_iter().any(|ok| ok) {
                return Err("抽查的新节点都没连上，先保留原来的节点。".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    #[test]
    fn count_only_actual_guard_traffic() {
        let target = Target {
            host: "example.org".into(),
            port: 8443,
            url: "https://example.org:8443/".into(),
            inferred: false,
        };
        let row = json!({"metadata":{"network":"tcp","sourceIP":"127.0.0.1","sourcePort":"12345","host":"EXAMPLE.org.","destinationPort":8443},"chains":["N4","Guard"]});
        let inspect = |r: Value| {
            summarize(&json!({"connections":[r]}), &json!([12345]), Some(&target)).unwrap()
        };
        assert_eq!(
            inspect(row.clone()),
            Traffic {
                busy: 1,
                confirmed: vec![4],
                ..Default::default()
            }
        );
        for (key, value) in [
            ("sourceIP", json!("127.0.0.2")),
            ("inboundName", json!("probe")),
            ("inboundUser", json!("N1")),
        ] {
            let mut r = row.clone();
            r["metadata"][key] = value;
            assert_eq!(inspect(r), Traffic::default());
        }
        for (key, value) in [
            ("sourcePort", json!(54321)),
            ("host", json!("other.org")),
            ("destinationPort", json!(443)),
            ("network", json!("udp")),
        ] {
            let mut r = row.clone();
            r["metadata"][key] = value;
            assert_eq!(
                inspect(r),
                Traffic {
                    busy: 1,
                    confirmed: vec![],
                    ..Default::default()
                }
            );
        }
        let mut r = row;
        r["chains"] = json!(["DIRECT"]);
        assert_eq!(inspect(r), Traffic::default());
        assert_eq!(summarize(&json!({}), &Value::Null, None), None);
        assert_eq!(
            summarize(&json!({"connections":null}), &Value::Null, None),
            Some(Traffic::default())
        );
    }
    fn mock(tag: &'static str) -> u16 {
        let s = free().unwrap();
        let port = s.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut c in s.incoming().flatten() {
                let mut buf = [0; 4096];
                let _ = c.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = c.read(&mut buf);
                if buf.starts_with(b"CONNECT ") {
                    let _ = c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                    let _ = c.read(&mut buf);
                }
                let code = if tag == "two" && String::from_utf8_lossy(&buf).contains("/check2") {
                    "403 Forbidden"
                } else {
                    "200 OK"
                };
                let _ = write!(
                    c,
                    "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tag}",
                    tag.len()
                );
            }
        });
        port
    }
    #[test]
    #[ignore = "requires local Mihomo"]
    fn routing() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap();
        let nodes = vec![
            json!({"name":"N1","type":"http","server":"127.0.0.1","port":mock("one")}),
            json!({"name":"N2","type":"http","server":"127.0.0.1","port":mock("two")}),
        ];
        let address = free().unwrap().local_addr().unwrap().to_string();
        let dir = exe.parent().unwrap().join("route-test");
        for process in [name, "other-test.exe"] {
            let mut cfg = config(nodes.clone(), process);
            // A hosts entry resolves before routing, so a loopback mapping
            // would exercise the local-relay rule instead of the process rule.
            if process != name {
                cfg["hosts"] = json!({"routing.invalid":"127.0.0.1"});
            }
            let k = Kernel::start(cfg, &address, dir.clone()).unwrap();
            assert_eq!(k.api.selected().as_deref(), Some("REJECT"));
            assert_eq!(
                k.api.delay("N1", "http://routing.invalid/").unwrap().status,
                200
            );
            assert_eq!(
                k.api
                    .delay("N2", "http://routing.invalid/check2")
                    .unwrap()
                    .status,
                403
            );
            let direct = mock("direct");
            for (id, expected) in [("N1", "one"), ("N2", "two")] {
                k.api.select(id).unwrap();
                let got = Client::builder()
                    .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
                    .timeout(Duration::from_secs(4))
                    .build()
                    .unwrap()
                    .get(format!("http://routing.invalid:{direct}/"))
                    .send()
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .text()
                    .unwrap();
                assert_eq!(got, if process == name { expected } else { "direct" });
            }
        }
    }
    #[test]
    #[ignore = "requires local Mihomo"]
    fn local_relay_stays_local_and_existing_stream_survives_failover() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap();
        let raw = free().unwrap();
        let endpoint = raw.local_addr().unwrap();
        let nodes = vec![
            json!({"name":"N0","type":"http","server":"127.0.0.1","port":endpoint.port()}),
            json!({"name":"N1","type":"http","server":"127.0.0.1","port":mock("second")}),
        ];
        let addr = free().unwrap().local_addr().unwrap().to_string();
        let cfg = config(nodes, name);
        assert_eq!(cfg["proxy-groups"].as_array().unwrap().len(), 1);
        let k = Kernel::start(cfg, &addr, exe.parent().unwrap().join("long-test")).unwrap();
        k.api.select("N1").unwrap();
        let get = |url: &str| {
            Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::all(format!("http://{addr}")).unwrap())
                .timeout(Duration::from_secs(4))
                .build()
                .unwrap()
                .get(url)
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .unwrap()
        };
        assert_eq!(
            get(&format!("http://127.0.0.1:{}/", mock("local"))),
            "local"
        );
        assert_eq!(
            k.api
                .entry_get("http://routing.invalid/")
                .unwrap()
                .text()
                .unwrap(),
            "second"
        );
        k.api.select("N0").unwrap();
        let mut stream = TcpStream::connect(&addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream
            .write_all(b"CONNECT stream.invalid:443 HTTP/1.1\r\nHost: stream.invalid:443\r\n\r\n")
            .unwrap();
        let worker = thread::spawn(move || {
            let (mut s, _) = raw.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
            let mut buf = [0; 4096];
            let n = s.read(&mut buf).unwrap();
            assert!(buf[..n].starts_with(b"CONNECT "));
            s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .unwrap();
            for _ in 0..2 {
                let mut b = [0; 4];
                s.read_exact(&mut b).unwrap();
                s.write_all(&b).unwrap();
            }
        });
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            stream.read_exact(&mut b).unwrap();
            headers.push(b[0]);
            assert!(headers.len() < 4096);
        }
        assert!(headers.starts_with(b"HTTP/1.1 200"));
        for data in [b"ping", b"pong"] {
            stream.write_all(data).unwrap();
            let mut reply = [0; 4];
            stream.read_exact(&mut reply).unwrap();
            assert_eq!(&reply, data);
            if data == b"ping" {
                let target = Target {
                    host: "stream.invalid".into(),
                    port: 443,
                    url: "https://stream.invalid/".into(),
                    inferred: false,
                };
                let apps = std::collections::HashMap::from([(std::process::id(), "codex")]);
                let diag = crate::diagnostics::snapshot(
                    Some(&apps),
                    stream.peer_addr().unwrap().port(),
                    Some(k.pid()),
                );
                let sample = k.api.connections(&diag["sources"], Some(&target)).unwrap();
                assert_eq!(sample.busy, 1);
                assert_eq!(sample.confirmed, vec![0]);
                assert_eq!(sample.flows.len(), 1);
                k.api.select("N1").unwrap();
                assert_eq!(get("http://routing.invalid/"), "second");
            }
        }
        worker.join().unwrap();
    }
}

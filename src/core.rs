use crate::{routing::Routing, sub::R, win};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Codex,
    Daily,
}
impl Track {
    pub const ALL: [Self; 2] = [Self::Codex, Self::Daily];
    pub fn group(self) -> &'static str {
        match self {
            Self::Codex => "Guard",
            Self::Daily => "Daily",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Daily => "日常上网",
        }
    }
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
#[derive(Default)]
pub struct Connections {
    pub counts: [usize; 2],
    pub routes: Vec<(String, &'static str)>,
}
fn summarize(v: &Value) -> Option<Connections> {
    let mut result = Connections::default();
    let rows = v.get("connections")?;
    if rows.is_null() {
        return Some(result);
    }
    for row in rows.as_array()? {
        let meta = &row["metadata"];
        if matches!(meta["sourceIP"].as_str(), Some("127.0.0.2" | "127.0.0.3"))
            || meta["inboundName"] == "probe"
            || meta["inboundUser"].as_str().is_some_and(|u| !u.is_empty())
        {
            continue;
        }
        let Some(chain) = row["chains"].as_array() else {
            continue;
        };
        let target = if let Some(track) = Track::ALL
            .into_iter()
            .find(|t| chain.iter().any(|v| v == t.group()))
        {
            result.counts[track as usize] += 1;
            if track == Track::Daily {
                "daily"
            } else {
                "codex"
            }
        } else if chain.iter().any(|v| v == "DIRECT") {
            "direct"
        } else {
            continue;
        };
        if result.routes.len() >= 12 {
            continue;
        }
        let Some(host) = meta["host"].as_str() else {
            continue;
        };
        let host = host.trim_end_matches('.');
        if !host.contains('.')
            || host.len() > 253
            || host.parse::<std::net::IpAddr>().is_ok()
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            continue;
        }
        let pair = (host.to_ascii_lowercase(), target);
        if !result.routes.contains(&pair) {
            result.routes.push(pair);
        }
    }
    Some(result)
}
impl Api {
    fn get(&self, path: &str) -> reqwest::blocking::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.key)
    }
    pub fn select(&self, track: Track, id: &str) -> R<()> {
        let ok = self
            .client
            .put(format!("{}/proxies/{}", self.base, track.group()))
            .bearer_auth(&self.key)
            .json(&json!({"name":id}))
            .send()
            .is_ok_and(|v| v.status().is_success());
        if ok && self.selected(track).as_deref() == Some(id) {
            Ok(())
        } else {
            Err(format!("{}没能换到新节点，稍后再试。", track.label()))
        }
    }
    pub fn selected(&self, track: Track) -> Option<String> {
        Some(
            self.get(&format!("/proxies/{}", track.group()))
                .send()
                .ok()?
                .json::<Value>()
                .ok()?["now"]
                .as_str()?
                .into(),
        )
    }
    pub fn connections(&self) -> Option<Connections> {
        let v = self
            .get("/connections")
            .timeout(Duration::from_millis(900))
            .send()
            .ok()?
            .error_for_status()
            .ok()?
            .json::<Value>()
            .ok()?;
        summarize(&v)
    }
    fn delay(&self, id: &str, url: &str, expected: &str) -> Option<u64> {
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
        (resp.status().as_str() == expected).then(|| (start.elapsed().as_millis() as u64).max(1))
    }
    fn entry_get(&self, track: Track, url: &str) -> Option<reqwest::blocking::Response> {
        let source = std::net::Ipv4Addr::new(127, 0, 0, 2 + track as u8);
        Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(&self.entry_addr).ok()?)
            .local_address(std::net::IpAddr::V4(source))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(7))
            .build()
            .ok()?
            .get(url)
            .send()
            .ok()
    }
    pub fn check_entry(&self, track: Track, id: &str) -> bool {
        let check = |url, status: u16| {
            self.entry_get(track, url)
                .is_some_and(|res| res.status().as_u16() == status)
        };
        let ok = match track {
            Track::Codex => check("https://chatgpt.com/robots.txt", 200),
            Track::Daily => {
                check("https://www.gstatic.com/generate_204", 204)
                    || check("https://cp.cloudflare.com/generate_204", 204)
            }
        };
        ok && self.selected(track).as_deref() == Some(id)
    }
    fn daily(&self, id: &str) -> Option<u64> {
        self.delay(id, "https://www.gstatic.com/generate_204", "204")
            .or_else(|| self.delay(id, "https://cp.cloudflare.com/generate_204", "204"))
    }
    pub fn probe(&self, track: Track, id: &str) -> (bool, Option<u64>) {
        if track == Track::Daily {
            let ms = self.daily(id);
            return (ms.is_some(), ms);
        }
        let ms = self.delay(id, "https://chatgpt.com/robots.txt", "200");
        (
            ms.is_some()
                || self
                    .delay(id, "https://www.gstatic.com/generate_204", "204")
                    .is_some(),
            ms,
        )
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
pub fn config(nodes: Vec<Value>, up: Option<u16>, process: &str, routing: &Routing) -> Value {
    let mut proxies = nodes;
    let mut choices: Vec<Value> = proxies.iter().map(|n| n["name"].clone()).collect();
    let fallback = if routing.device() {
        "REJECT"
    } else if let Some(port) = up {
        proxies.push(json!({"type":"http","name":"Before","server":"127.0.0.1","port":port}));
        "Before"
    } else {
        "DIRECT"
    };
    choices.insert(0, json!(fallback));
    let mut groups = vec![json!({"name":"Guard","type":"select","proxies":choices})];
    if routing.device() {
        groups.push(json!({"name":"Daily","type":"select","proxies":choices}));
    }
    json!({"bind-address":"127.0.0.1","allow-lan":false,"mode":"rule","log-level":"silent","find-process-mode":"always","ipv6":true,
 "profile":{"store-selected":false},"proxies":proxies,
 "proxy-groups":groups,"rules":routing.render(process,fallback)})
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
        // Dedicated loopback sources scope these checks to the test destinations.
        rules.push(json!(
            "AND,((SRC-IP-CIDR,127.0.0.2/32),(DOMAIN,chatgpt.com)),Guard"
        ));
        if cfg["proxy-groups"].as_array().unwrap().len() > 1 {
            for host in ["www.gstatic.com", "cp.cloudflare.com"] {
                rules.push(json!(format!(
                    "AND,((SRC-IP-CIDR,127.0.0.3/32),(DOMAIN,{host})),Daily"
                )));
            }
        }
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
            if k.api.selected(Track::Codex).is_some() && TcpStream::connect(addr).is_ok() {
                return Ok(k);
            }
        }
        Err("代理组件启动超时，请检查 17897 端口和 mihomo.exe 版本。".into())
    }
    pub fn run(cfg: Value) -> R<Self> {
        Self::start(cfg, win::LOCAL, win::root().join("core"))
    }
    pub fn validate(cfg: Value, check: usize, device: bool) -> R<()> {
        let addr = free()?.local_addr().unwrap().to_string();
        let k = Self::start(cfg, &addr, win::root().join("check"))?;
        if check > 0 {
            let (tx, rx) = std::sync::mpsc::channel();
            for offset in 0..check.min(6) {
                let api = k.api.clone();
                let tx = tx.clone();
                thread::spawn(move || {
                    let id = format!("N{}", offset * check / check.min(6));
                    let _ = tx.send(
                        api.delay(&id, "https://chatgpt.com/robots.txt", "200")
                            .is_some()
                            || (device && api.daily(&id).is_some()),
                    );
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
    fn routes_exclude_health_checks_and_never_include_urls() {
        let sample = summarize(&json!({"connections":[
            {"metadata":{"sourceIP":"127.0.0.2","host":"chatgpt.com"},"chains":["N1","Guard"]},
            {"metadata":{"sourceIP":"127.0.0.3","host":"www.gstatic.com"},"chains":["Daily"]},
            {"metadata":{"inboundName":"probe","host":"test.invalid"},"chains":["Guard"]},
            {"metadata":{"host":"X.COM"},"chains":["N1","Daily"]},
            {"metadata":{"host":"x.com"},"chains":["N1","Daily"]},
            {"metadata":{"host":"api.openai.com"},"chains":["N0","Guard"]},
            {"metadata":{"host":"qq.com"},"chains":["DIRECT"]},
            {"metadata":{"host":"10.0.0.1"},"chains":["DIRECT"]},
            {"metadata":{"host":"x.com/private?q=1"},"chains":["DIRECT"]},
            {"metadata":{"host":"old.invalid"},"chains":["Before"]}
        ]}))
        .unwrap();
        assert_eq!(sample.counts, [1, 2]);
        assert_eq!(
            sample.routes,
            [
                ("x.com".into(), "daily"),
                ("api.openai.com".into(), "codex"),
                ("qq.com".into(), "direct")
            ]
        );
        assert!(summarize(&json!({})).is_none());
        assert!(summarize(&json!({"connections":null}))
            .unwrap()
            .routes
            .is_empty());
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
            let k = Kernel::start(
                config(
                    nodes.clone(),
                    Some(mock("original")),
                    process,
                    &Routing::legacy(),
                ),
                &address,
                dir.clone(),
            )
            .unwrap();
            assert!(k
                .api
                .delay("N1", "http://routing.invalid/", "200")
                .is_some());
            assert!(k
                .api
                .delay("N1", "http://routing.invalid/", "204")
                .is_none());
            assert!(k
                .api
                .delay("N2", "http://routing.invalid/check2", "403")
                .is_some());
            for (id, expected) in [("N1", "one"), ("N2", "two")] {
                k.api.select(Track::Codex, id).unwrap();
                let got = Client::builder()
                    .proxy(reqwest::Proxy::all(format!("http://{address}")).unwrap())
                    .timeout(Duration::from_secs(4))
                    .build()
                    .unwrap()
                    .get("http://routing.invalid/")
                    .send()
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .text()
                    .unwrap();
                assert_eq!(
                    got,
                    if process == name {
                        expected
                    } else {
                        "original"
                    }
                );
            }
        }
    }
    #[test]
    #[ignore = "requires local Mihomo"]
    fn independent_groups_and_local_bypass() {
        use crate::routing::{Kind, Rule, Target};
        let nodes = vec![
            json!({"name":"N0","type":"http","server":"127.0.0.1","port":mock("first")}),
            json!({"name":"N1","type":"http","server":"127.0.0.1","port":mock("second")}),
        ];
        let mut routing = Routing::default();
        routing
            .add(Rule {
                kind: Kind::Domain,
                value: "custom.x.com".into(),
                target: Target::Codex,
            })
            .unwrap();
        routing
            .add(Rule {
                kind: Kind::Domain,
                value: "code.invalid".into(),
                target: Target::Codex,
            })
            .unwrap();
        let addr = free().unwrap().local_addr().unwrap().to_string();
        let cfg = config(nodes, Some(mock("old")), "other-test.exe", &routing);
        assert_eq!(cfg["proxies"].as_array().unwrap().len(), 2);
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("device-test");
        let k = Kernel::start(cfg, &addr, dir).unwrap();
        k.api.select(Track::Codex, "N0").unwrap();
        k.api.select(Track::Daily, "N1").unwrap();
        assert_eq!(
            k.api
                .entry_get(Track::Codex, "http://chatgpt.com/robots.txt")
                .unwrap()
                .text()
                .unwrap(),
            "first"
        );
        assert_eq!(
            k.api
                .entry_get(Track::Daily, "http://www.gstatic.com/generate_204")
                .unwrap()
                .text()
                .unwrap(),
            "second"
        );
        let get = |url: &str| {
            Client::builder()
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
        assert_eq!(get("http://sub.code.invalid/"), "first");
        assert_eq!(get("http://x.com/"), "second");
        assert_eq!(get("http://pbs.twimg.com/"), "second");
        assert_eq!(get("http://custom.x.com/"), "first");
        assert_eq!(get("http://api.openai.com/"), "first");
        assert_eq!(get("http://claude.ai/"), "first");
        assert_eq!(get("http://api.anthropic.com/"), "first");
        assert_eq!(get("http://other.invalid/"), "second");
        assert_eq!(
            get(&format!("http://127.0.0.1:{}/", mock("local"))),
            "local"
        );
        k.api.select(Track::Daily, "REJECT").unwrap();
        assert!(!k
            .api
            .entry_get(Track::Daily, "http://cp.cloudflare.com/generate_204")
            .is_some_and(|r| r.status().is_success()));
        assert_eq!(get("http://code.invalid/"), "first");
        assert_eq!(k.api.selected(Track::Daily).as_deref(), Some("REJECT"));
        assert!(k.api.connections().is_some());
    }
}

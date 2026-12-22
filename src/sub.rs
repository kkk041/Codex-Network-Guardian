use base64::{engine::general_purpose::*, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{collections::HashSet, io::Read, time::Duration};
use url::Url;
pub type R<T> = Result<T, String>;
#[derive(Clone, Serialize, Deserialize)]
pub struct Feed {
    pub url: String,
    pub label: String,
    pub kind: String,
    pub nodes: Vec<V>,
    pub skipped: usize,
    pub updated: u64,
}
fn decode(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('=');
    String::from_utf8(
        STANDARD_NO_PAD
            .decode(s)
            .or_else(|_| URL_SAFE_NO_PAD.decode(s))
            .ok()?,
    )
    .ok()
}
fn unquote(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}
fn port(v: &V) -> Option<u16> {
    v.as_u64()
        .and_then(|i| u16::try_from(i).ok())
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|&v| v > 0)
}
fn clean(mut v: V) -> Option<V> {
    let ty = v["type"].as_str()?.to_ascii_lowercase();
    let host = v["server"].as_str()?.trim().to_ascii_lowercase();
    if host.is_empty()
        || host.contains(['/', '@', '\\', ' '])
        || host == "localhost"
        || host.ends_with(".local")
    {
        return None;
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        if ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_multicast()
            || matches!(ip,std::net::IpAddr::V4(a) if a.is_private()||a.is_link_local())
        {
            return None;
        }
    }
    let p = port(&v["port"])?;
    let required: &[&str] = match ty.as_str() {
        "ss" | "ssr" => &["cipher", "password"],
        "vless" | "vmess" => &["uuid"],
        "trojan" | "hysteria2" | "anytls" => &["password"],
        "tuic" => &["uuid", "password"],
        "http" | "socks5" => &[],
        _ => return None,
    };
    for &key in required {
        if v[key].is_number() {
            v[key] = json!(v[key].to_string())
        }
        if v[key].as_str().unwrap_or("").is_empty() {
            return None;
        }
    }
    let label: String = v["name"]
        .as_str()
        .unwrap_or(&ty)
        .chars()
        .filter(|c| !c.is_control())
        .take(90)
        .collect();
    let mut n = json!({"name":label,"type":ty,"server":host,"port":p});
    // Never accept a provider's routing, local files, controller, DNS, or executable settings.
    for key in "cipher password uuid alterId network tls udp servername sni alpn client-fingerprint fingerprint flow ws-opts grpc-opts reality-opts http-opts h2-opts plugin plugin-opts obfs obfs-password obfs-param protocol protocol-param username up down packet-encoding tfo congestion-controller udp-relay-mode".split_whitespace(){
 if !v[key].is_null(){n[key]=v[key].clone()}
 }
    if !n["plugin"].is_null()
        && !matches!(
            n["plugin"].as_str()?,
            "obfs" | "v2ray-plugin" | "shadow-tls"
        )
    {
        return None;
    }
    if ty == "vmess" {
        if n["cipher"].is_null() {
            n["cipher"] = json!("auto")
        }
        if n["alterId"].is_null() {
            n["alterId"] = json!(0)
        }
    }
    Some(n)
}
fn transport(n: &mut V, net: &str, path: &str, host: &str) -> Option<()> {
    match net {
        "" | "tcp" | "none" => {}
        "ws" => {
            n["network"] = json!("ws");
            n["ws-opts"] = json!({"path":path});
            if !host.is_empty() {
                n["ws-opts"]["headers"] = json!({"Host":host})
            }
        }
        "grpc" => {
            n["network"] = json!("grpc");
            n["grpc-opts"] = json!({"grpc-service-name":path})
        }
        _ => return None,
    }
    Some(())
}
fn uri(line: &str) -> Option<V> {
    let (ty, rest) = line.split_once("://")?;
    if ty == "vmess" {
        let a: V = serde_json::from_str(&decode(rest)?).ok()?;
        let mut n = json!({"name":a["ps"],"type":ty,"server":a["add"],"port":a["port"],"uuid":a["id"],"cipher":a["scy"],"alterId":a["aid"].as_str().and_then(|x|x.parse::<u32>().ok()).or(a["aid"].as_u64().map(|x|x as u32)).unwrap_or(0),"tls":a["tls"]=="tls","servername":a["sni"]});
        transport(
            &mut n,
            a["net"].as_str().unwrap_or(""),
            a["path"].as_str().unwrap_or("/"),
            a["host"].as_str().unwrap_or(""),
        )?;
        return Some(n);
    }
    if ty == "ssr" {
        let decoded = decode(rest)?;
        let (a, q) = decoded.split_once("/?").unwrap_or((&decoded, ""));
        let mut f = a.rsplitn(6, ':');
        let mut n = json!({"type":"ssr","password":decode(f.next()?)?,"obfs":f.next()?,"cipher":f.next()?,"protocol":f.next()?,"port":f.next()?,"server":f.next()?});
        for (k, x) in url::form_urlencoded::parse(q.as_bytes()) {
            match k.as_ref() {
                "remarks" => n["name"] = json!(decode(&x)?),
                "obfsparam" => n["obfs-param"] = json!(decode(&x)?),
                "protoparam" => n["protocol-param"] = json!(decode(&x)?),
                _ => {}
            }
        }
        return Some(n);
    }
    let normalized = if ty == "ss" && !rest.split('#').next()?.contains('@') {
        let (s, label) = rest.split_once('#').unwrap_or((rest, ""));
        format!("ss://{}#{}", decode(s.trim_end_matches('/'))?, label)
    } else {
        line.into()
    };
    let u = Url::parse(&normalized).ok()?;
    let q = |key: &str| {
        u.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let mut n = json!({"name":unquote(u.fragment().unwrap_or(ty)),"type":ty,"server":u.host_str()?,"port":u.port()?});
    let id = unquote(u.username());
    match ty {
        "ss" => {
            if !q("plugin").is_empty() {
                return None;
            }
            let pair = if let Some(p) = u.password() {
                format!("{id}:{}", unquote(p))
            } else {
                decode(&id)?
            };
            let (c, p) = pair.split_once(':')?;
            n["cipher"] = json!(c);
            n["password"] = json!(p)
        }
        "trojan" | "vless" | "anytls" | "hy2" | "hysteria2" => {
            if ty == "hy2" {
                n["type"] = json!("hysteria2")
            }
            if ty == "vless" {
                n["uuid"] = json!(id);
                n["tls"] = json!(matches!(q("security").as_str(), "tls" | "reality"))
            } else {
                n["password"] = json!(id)
            }
            for k in ["sni", "flow", "fp", "obfs", "obfs-password"] {
                let x = q(k);
                if !x.is_empty() {
                    n[match k {
                        "fp" => "client-fingerprint",
                        "sni" if ty == "vless" => "servername",
                        _ => k,
                    }] = json!(x)
                }
            }
            if q("security") == "reality" {
                n["reality-opts"] = json!({"public-key":q("pbk"),"short-id":q("sid")})
            }
            let net = q("type");
            let path = if net == "grpc" {
                q("serviceName")
            } else {
                q("path")
            };
            transport(&mut n, &net, &path, &q("host"))?;
        }
        _ => return None,
    }
    Some(n)
}
fn surge(line: &str) -> Option<V> {
    let (label, params) = line.split_once('=')?;
    let mut parts = params.split(',').map(str::trim);
    let kind = parts.next()?.to_lowercase();
    let mut n = json!({"name":label.trim(),"type":match kind.as_str(){"https"=>"http","shadowsocks"=>"ss",s=>s},"server":parts.next()?,"port":parts.next()?});
    if kind == "https" {
        n["tls"] = json!(true)
    }
    let mut ws = false;
    let mut path = "/";
    let mut host = "";
    for piece in parts {
        let Some((key, val)) = piece.split_once('=') else {
            if !piece.is_empty() {
                return None;
            }
            continue;
        };
        let v = val.trim().trim_matches('"');
        match key.trim() {
            "encrypt-method" => n["cipher"] = json!(v),
            "username" if kind == "vmess" || kind == "vless" => n["uuid"] = json!(v),
            "username" | "password" | "uuid" => n[key.trim()] = json!(v),
            "sni" => {
                n[if matches!(kind.as_str(), "vmess" | "vless") {
                    "servername"
                } else {
                    "sni"
                }] = json!(v)
            }
            "tls" => n["tls"] = json!(v == "true"),
            "udp-relay" => n["udp"] = json!(v == "true"),
            "ws" => ws = v == "true",
            "ws-path" => path = v,
            "ws-headers" => host = v.strip_prefix("Host:").unwrap_or("").trim(),
            "obfs" if v == "tls" || v == "http" => {
                n["plugin"] = json!("obfs");
                n["plugin-opts"]["mode"] = json!(v)
            }
            "obfs-host" => n["plugin-opts"]["host"] = json!(v),
            "obfs" | "plugin" => return None,
            _ => {}
        }
    }
    if ws {
        transport(&mut n, "ws", path, host)?
    }
    Some(n)
}
pub fn parse(input: &str) -> R<(String, Vec<V>, usize)> {
    let text = input.trim_start_matches('\u{feff}').trim();
    let decoded = if !text.contains("://") && !text.contains(':') && !text.starts_with('[') {
        decode(&text.split_whitespace().collect::<String>())
    } else {
        None
    };
    let s = decoded.as_deref().unwrap_or(text);
    let mut nodes = vec![];
    let mut skipped = 0;
    let mut push = |v: Option<V>| {
        if let Some(n) = v.and_then(clean) {
            nodes.push(n)
        } else {
            skipped += 1
        }
    };
    let kind = if s.lines().any(|l| l.trim().starts_with("proxies:")) || s.starts_with('{') {
        let y: V = serde_yaml::from_str(s).map_err(|_| "Clash YAML 解析失败")?;
        for n in y["proxies"].as_array().ok_or("未找到内嵌 proxies 列表")? {
            push(Some(n.clone()))
        }
        "Clash"
    } else {
        let mut inside = !s.starts_with('[');
        let mut is_surge = false;
        for l in s.lines().map(str::trim) {
            if l.starts_with('[') {
                inside = l.eq_ignore_ascii_case("[Proxy]");
                continue;
            }
            if !inside || l.is_empty() || l.starts_with(['#', ';']) || l.starts_with("//") {
                continue;
            }
            if l.contains("://") {
                push(uri(l))
            } else if l.contains('=') {
                is_surge = true;
                push(surge(l))
            }
        }
        if is_surge {
            "Surge"
        } else if decoded.is_some() {
            "Base64"
        } else {
            "URI"
        }
    };
    if nodes.is_empty() {
        return Err("未识别到有效节点，可能是登录页、订阅过期或格式不受支持".into());
    }
    if nodes.len() > 600 {
        return Err("单个订阅超过 600 个节点".into());
    }
    Ok((kind.into(), nodes, skipped))
}
pub fn subscription_url(raw: &str) -> R<Url> {
    let mut url = Url::parse(raw.trim()).map_err(|_| "订阅地址无效")?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err("仅接受 HTTPS 订阅地址".into());
    }
    // A fragment is never sent to the provider. Keep the signed query untouched.
    url.set_fragment(None);
    Ok(url)
}
pub fn fetch(raw: &str, label: String) -> R<Feed> {
    let url = subscription_url(raw)?;
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .user_agent("clash.meta/1.19")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(18));
    if let Some(p) = crate::win::previous()?.upstream().ok().flatten() {
        builder = builder.proxy(
            reqwest::Proxy::https(format!("http://127.0.0.1:{p}")).map_err(|_| "原代理不可用")?,
        )
    }
    let c = builder.build().map_err(|_| "无法初始化 HTTPS")?;
    let response = c
        .get(url.clone())
        .send()
        .map_err(|_| "拉取失败，请检查网络、证书和订阅地址")?;
    if !response.status().is_success() {
        return Err(format!("订阅服务返回 HTTP {}", response.status().as_u16()));
    }
    let mut buf = vec![];
    response
        .take(4_194_305)
        .read_to_end(&mut buf)
        .map_err(|_| "下载中断")?;
    if buf.len() > 4_194_304 {
        return Err("订阅超过 4 MiB".into());
    }
    let (kind, nodes, skipped) =
        parse(std::str::from_utf8(&buf).map_err(|_| "订阅不是 UTF-8 文本")?)?;
    Ok(Feed {
        url: url.to_string(),
        label,
        kind,
        nodes,
        skipped,
        updated: crate::now(),
    })
}
pub fn merge(feeds: &[Feed]) -> Vec<V> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for feed in feeds {
        for n in &feed.nodes {
            let mut key = n.clone();
            key.as_object_mut().unwrap().remove("name");
            if seen.insert(key.to_string()) {
                out.push(n.clone())
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_before_checking_duplicates() {
        let a = subscription_url(" https://EXAMPLE.org:443#first ").unwrap();
        assert_eq!(a.as_str(), "https://example.org/");
        assert_eq!(a, subscription_url("https://example.org/#other").unwrap());
        let b = subscription_url("https://example.org/sub?type=a%2Fb&via=clash#title").unwrap();
        assert_eq!(b.query(), Some("type=a%2Fb&via=clash"));
        assert!(subscription_url("http://example.org").is_err());
        assert!(subscription_url("https://name@example.org").is_err());
    }
    #[test]
    fn yaml_filters() {
        let (_,a,b)=parse("proxies:\n  - {name: JP, type: ss, server: example.org, port: 443, password: test, cipher: aes-128-gcm, dialer-proxy: abc}\n  - {type: direct}\nrules: [MATCH,DIRECT]").unwrap();
        assert_eq!(b, 1);
        assert!(a[0]["dialer-proxy"].is_null())
    }
    #[test]
    fn surge_sections() {
        let (_,a,b)=parse("[General]\na=1\n[Proxy]\nUS = ss, example.org, 443, encrypt-method=aes-128-gcm, password=test\n[Rule]\nFINAL,DIRECT").unwrap();
        assert_eq!(b, 0);
        assert_eq!(a[0]["port"], 443)
    }
    #[test]
    fn common() {
        let (_, a, _) = parse(&STANDARD.encode(
            "ss://YWVzLTEyOC1nY206dGVzdA@example.org:443#JP\ntrojan://test@example.org:443#test",
        ))
        .unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["password"], "test")
    }
    #[test]
    fn bad() {
        for x in [
            "<html>no</html>",
            "[]",
            "proxies: []",
            "proxies: [{type: http, server: 127.0.0.1, port: 80}]",
        ] {
            assert!(parse(x).is_err())
        }
    }
}

use std::{
    env, fs,
    net::{IpAddr, ToSocketAddrs},
    path::PathBuf,
};
use url::Url;

#[derive(Clone, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    Unknown,
    Local,
    Remote(Target),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub url: String,
    pub inferred: bool,
}

fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 168, ..]
                | [192, 0, 0 | 2, _]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            matches!(ip.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..]
                )
        }
    }
}
impl Target {
    pub fn public_dns(&self) -> bool {
        let Ok(mut addrs) = (self.host.as_str(), self.port).to_socket_addrs() else {
            return false;
        };
        addrs.next().is_some_and(|a| public(a.ip())) && addrs.all(|a| public(a.ip()))
    }
}

impl Provider {
    pub fn target(&self) -> Option<&Target> {
        if let Self::Remote(t) = self {
            Some(t)
        } else {
            None
        }
    }
    pub fn read() -> Self {
        let Some(home) = env::var_os("CODEX_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex")))
        else {
            return Self::Unknown;
        };
        let text = match fs::read_to_string(home.join("config.toml")) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            _ => return Self::Unknown,
        };
        Self::parse(&text, env::var("OPENAI_BASE_URL").ok().as_deref()).unwrap_or_default()
    }
    fn parse(text: &str, base: Option<&str>) -> Option<Self> {
        let cfg: toml::Table = toml::from_str(text).ok()?;
        let profile = match cfg.get("profile") {
            Some(id) => Some(cfg.get("profiles")?.get(id.as_str()?)?.as_table()?),
            None => None,
        };
        let get = |key: &str| profile.and_then(|p| p.get(key)).or_else(|| cfg.get(key));
        let id = match get("model_provider") {
            Some(id) => id.as_str()?,
            None => "openai",
        };
        let custom = profile
            .and_then(|p| p.get("model_providers"))
            .and_then(|p| p.get(id))
            .or_else(|| cfg.get("model_providers")?.get(id));
        let mut inferred = false;
        let value = if let Some(p) = custom {
            p.get("base_url")?.as_str()?
        } else if id == "openai" {
            if let Some(url) = get("openai_base_url") {
                url.as_str()?
            } else if let Some(url) = base.filter(|s| !s.is_empty()) {
                url
            } else if get("forced_login_method").and_then(|v| v.as_str()) == Some("api") {
                "https://api.openai.com"
            } else {
                inferred = true;
                get("chatgpt_base_url").map_or(Some("https://chatgpt.com"), |v| v.as_str())?
            }
        } else {
            return None;
        };
        let url = Url::parse(value).ok()?;
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let host = url
            .host_str()?
            .trim_end_matches('.')
            .trim_matches(['[', ']']);
        if let Ok(ip) = host.parse::<IpAddr>() {
            if !public(ip) {
                return Some(Self::Local);
            }
        } else if !host.contains('.')
            || [
                "localhost",
                "local",
                "home",
                "lan",
                "internal",
                "localdomain",
                "corp",
                "test",
                "invalid",
                "home.arpa",
            ]
            .iter()
            .any(|s| host.ends_with(&format!(".{s}")))
        {
            return Some(Self::Local);
        }
        if url.scheme() != "https" || url.port() == Some(0) {
            return None;
        }
        // Never forward a configured path, query, headers or credentials to probes.
        Some(Self::Remote(Target {
            host: host.into(),
            port: url.port_or_known_default()?,
            url: format!("{}/", url.origin().ascii_serialization()),
            inferred,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_overrides_and_strips_private_fields() {
        let p = Provider::parse(
            r#"model_provider='openai'
profile='work'
[profiles.work]
model_provider='custom'
[model_providers.custom]
base_url='https://API.Example.org:8443/v1/private?token=hidden#secret'
"#,
            None,
        )
        .unwrap();
        let t = p.target().unwrap();
        assert_eq!(t.url, "https://api.example.org:8443/");
        assert_eq!(t.port, 8443);
        assert!(!t.inferred);
    }
    #[test]
    fn never_probe_relays_or_guess_custom_endpoints() {
        for addr in [
            "http://127.0.0.1:15721/v1",
            "https://localhost.",
            "https://10.0.0.2",
            "https://[::ffff:127.0.0.1]",
            "https://[fd00::1]",
            "https://team.lan",
            "https://192.168.1.4",
            "https://169.254.169.254",
        ] {
            assert!(matches!(
                Provider::parse("", Some(addr)),
                Some(Provider::Local)
            ));
        }
        for config in [
            "model_provider='missing'",
            "profile='missing'",
            "not toml",
            "openai_base_url='https://user:password@example.org'",
            "openai_base_url='http://api.example.org'",
        ] {
            assert!(Provider::parse(config, None).is_none());
        }
        assert!(
            Provider::parse("", None)
                .unwrap()
                .target()
                .unwrap()
                .inferred
        );
        assert_eq!(
            Provider::parse("openai_base_url='https://example.org/v1'", None)
                .unwrap()
                .target()
                .unwrap()
                .host,
            "example.org"
        );
    }
}

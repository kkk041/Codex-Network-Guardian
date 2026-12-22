use crate::sub::R;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Codex,
    Device,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    #[default]
    Smart,
    Direct,
    Proxy,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    App,
    Domain,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Direct,
    Daily,
    Codex,
}
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub kind: Kind,
    pub value: String,
    pub target: Target,
}
impl Rule {
    fn normalize(&mut self) -> R<()> {
        self.value = self.value.trim().to_ascii_lowercase();
        let v = self.value.as_str();
        match self.kind {
            Kind::App => {
                if v.len() > 160
                    || !v.ends_with(".exe")
                    || v.len() <= 4
                    || v.starts_with('.')
                    || !v.chars().all(|c| c.is_alphanumeric() || " .-_".contains(c))
                {
                    return Err("请输入程序文件名，例如 chrome.exe，不用填文件夹路径。".into());
                }
            }
            Kind::Domain => {
                if v.len() > 253
                    || !v.contains('.')
                    || v.parse::<std::net::IpAddr>().is_ok()
                    || v.split('.').any(|p| {
                        p.is_empty()
                            || p.len() > 63
                            || p.starts_with('-')
                            || p.ends_with('-')
                            || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                {
                    return Err(
                        "请只填网站域名，例如 example.com，不用填 https:// 或后面的路径。".into(),
                    );
                }
            }
        }
        Ok(())
    }
    fn render(&self) -> String {
        let kind = match self.kind {
            Kind::App => "PROCESS-NAME",
            Kind::Domain => "DOMAIN-SUFFIX",
        };
        let target = match self.target {
            Target::Direct => "DIRECT",
            Target::Daily => "Daily",
            Target::Codex => "Guard",
        };
        format!("{kind},{},{target}", self.value)
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Routing {
    pub scope: Scope,
    pub policy: Policy,
    pub rules: Vec<Rule>,
}
impl Default for Routing {
    fn default() -> Self {
        Self {
            scope: Scope::Device,
            policy: Policy::Smart,
            rules: vec![],
        }
    }
}
impl Routing {
    pub fn legacy() -> Self {
        Self {
            scope: Scope::Codex,
            ..Self::default()
        }
    }
    pub fn device(&self) -> bool {
        self.scope == Scope::Device
    }
    pub fn validate(&mut self) -> R<()> {
        if self.rules.len() > 100 {
            return Err("最多可以保存 100 条规则。".into());
        }
        for rule in &mut self.rules {
            rule.normalize()?;
        }
        Ok(())
    }
    pub fn add(&mut self, mut rule: Rule) -> R<()> {
        rule.normalize()?;
        if self.rules.len() >= 100 {
            return Err("已保存 100 条规则，请先删掉一条再添加。".into());
        }
        if self
            .rules
            .iter()
            .any(|r| r.kind == rule.kind && r.value == rule.value)
        {
            return Err("已经有这条规则了，请先删掉旧的再添加。".into());
        }
        self.rules.insert(0, rule);
        Ok(())
    }
    pub fn render(&self, process: &str, fallback: &str) -> Vec<String> {
        let codex = format!("PROCESS-NAME,{process},Guard");
        if !self.device() {
            return vec![codex, format!("MATCH,{fallback}")];
        }
        // Keep literal local destinations off the providers without resolving every public hostname.
        let mut rules: Vec<String> = ["localhost", "local", "lan", "home.arpa"]
            .map(|v| format!("DOMAIN-SUFFIX,{v},DIRECT"))
            .into();
        rules.push("DOMAIN-REGEX,^[^.]+$,DIRECT".into());
        for net in [
            "0.0.0.0/8",
            "127.0.0.0/8",
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "169.254.0.0/16",
            "100.64.0.0/10",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
        ] {
            rules.push(format!("IP-CIDR,{net},DIRECT,no-resolve"));
        }
        rules.extend(self.rules.iter().map(Rule::render));
        rules.push(codex);
        for app in [
            "cc-switch.exe",
            "cc_switch.exe",
            "ccswitch.exe",
            "cc switch.exe",
        ] {
            rules.push(format!("PROCESS-NAME,{app},Guard"));
        }
        if self.policy == Policy::Smart {
            for domain in [
                "openai.com",
                "chatgpt.com",
                "oaistatic.com",
                "oaiusercontent.com",
                "claude.ai",
                "claude.com",
                "anthropic.com",
                "claudeusercontent.com",
            ] {
                rules.push(format!("DOMAIN-SUFFIX,{domain},Guard"));
            }
            for domain in ["x.com", "twitter.com", "twimg.com", "t.co"] {
                rules.push(format!("DOMAIN-SUFFIX,{domain},Daily"));
            }
            for domain in [
                "cn",
                "baidu.com",
                "bilibili.com",
                "qq.com",
                "weixin.com",
                "taobao.com",
                "tmall.com",
                "jd.com",
                "aliyun.com",
                "alicdn.com",
                "alipay.com",
                "163.com",
                "zhihu.com",
                "douyin.com",
                "mi.com",
            ] {
                rules.push(format!("DOMAIN-SUFFIX,{domain},DIRECT"));
            }
        }
        rules.push(
            if self.policy == Policy::Direct {
                "MATCH,DIRECT"
            } else {
                "MATCH,Daily"
            }
            .into(),
        );
        rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_validated_literals_become_rules() {
        let mut r = Routing::default();
        for (kind, value) in [
            (Kind::Domain, "https://a.com"),
            (Kind::Domain, "a.com,DIRECT"),
            (Kind::Domain, "1.2.3.4"),
            (Kind::App, "*"),
            (Kind::App, "a.exe\nMATCH,b.exe"),
            (Kind::App, "C:\\foo.exe"),
        ] {
            assert!(r
                .add(Rule {
                    kind,
                    value: value.into(),
                    target: Target::Daily
                })
                .is_err());
        }
        assert!(r.rules.is_empty());
    }
    #[test]
    fn priority_and_scope() {
        let mut r = Routing::default();
        let add = Rule {
            kind: Kind::Domain,
            value: "Example.CN".into(),
            target: Target::Codex,
        };
        r.add(add.clone()).unwrap();
        assert!(r.add(add).is_err());
        r.add(Rule {
            kind: Kind::App,
            value: "My Browser.exe".into(),
            target: Target::Direct,
        })
        .unwrap();
        let list = r.render("codex.exe", "Before");
        let pos = |s: &str| list.iter().position(|x| x == s).unwrap();
        assert!(
            pos("IP-CIDR,10.0.0.0/8,DIRECT,no-resolve") < pos("PROCESS-NAME,my browser.exe,DIRECT")
        );
        assert!(pos("PROCESS-NAME,my browser.exe,DIRECT") < pos("DOMAIN-SUFFIX,example.cn,Guard"));
        assert!(pos("DOMAIN-SUFFIX,example.cn,Guard") < pos("PROCESS-NAME,codex.exe,Guard"));
        assert!(pos("PROCESS-NAME,codex.exe,Guard") < pos("DOMAIN-SUFFIX,cn,DIRECT"));
        r.policy = Policy::Direct;
        assert_eq!(
            r.render("codex.exe", "Before").last().unwrap(),
            "MATCH,DIRECT"
        );
        r.scope = Scope::Codex;
        assert_eq!(
            r.render("codex.exe", "Before"),
            ["PROCESS-NAME,codex.exe,Guard", "MATCH,Before"]
        );
    }
}

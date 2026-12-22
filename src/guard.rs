use crate::{
    core::{self, Kernel, Track},
    diagnostics, now,
    routing::{Policy, Routing, Scope},
    sub::{self, Feed, R},
    win,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc::*, Arc, Mutex},
    thread,
    time::Duration,
};

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default = "Routing::legacy")]
    routing: Routing,
    feeds: Vec<Feed>,
    take: bool,
    paused: bool,
    history: VecDeque<(u64, String)>,
}
impl Store {
    fn load() -> R<Self> {
        let path = win::root().join("settings.bin");
        if !path.exists() {
            return Ok(Self::default());
        }
        let bytes = std::fs::read(path).map_err(|_| "打不开已保存的订阅，请检查文件权限。")?;
        Self::decode(&win::crypt(&bytes, false)?)
    }
    fn decode(bytes: &[u8]) -> R<Self> {
        let mut db: Self =
            serde_json::from_slice(bytes).map_err(|_| "读不懂已保存的设置，暂时不会改动它们。")?;
        db.routing.validate()?;
        for (_, text) in &mut db.history {
            *text = plain_record(text);
        }
        // Older caches can contain a fragment. Compare updates with the same
        // canonical URL that fetch() returns, without rewriting signed queries.
        for feed in &mut db.feeds {
            feed.url = sub::subscription_url(&feed.url)?.to_string();
        }
        Ok(db)
    }
    fn save(&self) -> R<()> {
        win::save(
            "settings.bin",
            &win::crypt(&serde_json::to_vec(self).unwrap(), true)?,
        )
    }
}
fn plain_record(text: &str) -> String {
    if let Some((id, detail)) = text.split_once(' ').filter(|(id, _)| id.starts_with('#')) {
        if let Some(rest) = detail.strip_prefix("预警：") {
            let (why, last) = rest.split_once("，上次 ").unwrap_or((rest, "未知"));
            let reason = match why {
                "辅助站可达，目标站未通过" => "其他网站能打开，但这次没连上 ChatGPT",
                "目标站和辅助站均未通过" => "两个测试网站都没连上",
                _ => "这次没连上",
            };
            let previous = if last == "未知" {
                String::new()
            } else {
                format!("上次用时 {}。", last.replace(" ms", " 毫秒"))
            };
            return format!("Codex · {id} {reason}，正在重试。{previous}");
        }
        if let Some(wait) = detail.strip_prefix("目标站探测恢复，耗时 ") {
            return format!("Codex · {id} 又能连上了。从第一次没连上到现在过了 {wait}。");
        }
        if detail.contains("暂时隔离") {
            let reason = if detail.starts_with("连续失败") {
                "连续 3 次没连上"
            } else {
                "换过去后没连上"
            };
            return format!("Codex · {id} {reason}，先跳过它，正在找其他节点。");
        }
    }
    match text {
        "已释放 Windows 系统代理" | "无健康候选线路，已回退原网络" => {
            "已换回原来的网络。"
        }
        "已授权接管，等待健康线路" => "已允许管理网络，等找到能用的节点再切换。",
        "已切回观察模式" | "现在只测速，不改变网络。" => {
            "代理未开启，测速不会改变上网方式。"
        }
        "管理范围已更改。现在只测速，想用新范围请重新开启网络管理。" => {
            "管理范围已更改，请重新开启代理。"
        }
        "请关闭其他代理软件，再重新开启网络管理。" => {
            "其他程序改了系统代理，请先检查连接。"
        }
        "系统代理已接管，按进程分流" => "Guardian 已开始为 Codex 管理网络。",
        "检测已停止，内核已退出" => "已停止测速，代理组件已关闭。",
        "已恢复自动守护" => "已继续守护。",
        "已锁定首选节点，失效时允许回退" => {
            "已选好优先使用的节点，连不上时会换一个。"
        }
        "已解除锁定" => "已改回自动选节点。",
        "订阅已通过内核校验并保存" => "已检查并保存订阅。",
        "检测到 Codex，开始分批测速" => "Codex 已打开，正在逐个检查节点。",
        "检测到运行间隔或本地出口地址变化，重新评估线路" => {
            "电脑刚唤醒或换了网络，正在重新测速。"
        }
        "未检测到本地路由，暂缓刷新订阅" => "电脑似乎没联网，稍后再更新订阅。",
        "全部节点连续三次失败，重新拉取订阅" => {
            "所有节点都连续 3 次没连上，正在更新订阅。"
        }
        "其他程序更改了系统代理，已取消接管" | "系统代理已被其他程序修改，不会争抢设置" => {
            "其他程序改了网络设置，Guardian 已停止管理。"
        }
        "内核异常退出，将自动重试" => "代理组件意外关闭了，稍后会再试。",
        "无法确认内核状态，已回退原网络" => "代理组件没有回应，已换回原来的网络。",
        _ => {
            return text
                .replace("已选择线路 #", "已选节点 #")
                .replace("，评分 ", "，得分 ")
                .replace("观察模式", "只测速")
                .replace("恢复守护", "继续守护")
                .replace("接管系统代理", "管理网络")
        }
    }
    .into()
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Quality {
    checks: u32,
    passes: u32,
    updated: u64,
}
impl Quality {
    fn record(&mut self, passed: bool, t: u64) {
        if self.checks >= 200 {
            self.checks /= 2;
            self.passes /= 2;
        }
        self.checks += 1;
        self.passes += u32::from(passed);
        self.updated = t;
    }
    fn weight(&self) -> f64 {
        10. * self.passes as f64 / self.checks.max(5) as f64
    }
}

#[derive(Default, Clone, Serialize)]
struct Node {
    name: String,
    proto: String,
    source: String,
    last: u64,
    delay: Option<u64>,
    fail: u32,
    score: u32,
    jitter: u64,
    ok: u32,
    reach: bool,
    quarantine: u64,
    quality: Quality,
    #[serde(skip)]
    key: String,
    #[serde(skip)]
    samples: VecDeque<(bool, Option<u64>)>,
}
impl Node {
    fn reset_samples(&mut self) {
        self.last = 0;
        self.delay = None;
        self.fail = 0;
        self.quarantine = 0;
        self.samples.clear();
        self.score = 0;
        self.jitter = 0;
        self.ok = 0;
        self.reach = false;
    }
    fn record(&mut self, reach: bool, ms: Option<u64>, t: u64) {
        self.quality.record(ms.is_some(), t);
        self.last = t;
        self.delay = ms;
        self.reach = reach;
        self.fail = if ms.is_some() {
            0
        } else {
            self.fail.saturating_add(1)
        };
        if self.fail >= 3 {
            self.quarantine = t + 90;
        }
        if ms.is_some() {
            self.quarantine = 0;
        }
        self.samples.push_back((reach, ms));
        if self.samples.len() > 30 {
            self.samples.pop_front();
        }
        let delays: Vec<_> = self.samples.iter().filter_map(|x| x.1).collect();
        let total = self.samples.len() as f64;
        let success = delays.len() as f64 / total;
        self.ok = (success * 100.).round() as u32;
        self.jitter = delays.windows(2).map(|x| x[0].abs_diff(x[1])).sum::<u64>()
            / delays.len().saturating_sub(1).max(1) as u64;
        let avg = delays.iter().sum::<u64>() as f64 / delays.len().max(1) as f64;
        self.score = if delays.is_empty() {
            0
        } else {
            (30. * self.samples.iter().filter(|x| x.0).count() as f64 / total
                + 25. * success
                + 20. / (1. + self.jitter as f64 / 150.)
                + 15. / (1. + avg / 400.)
                + self.quality.weight())
            .round() as u32
        };
    }
    fn good(&self, t: u64) -> bool {
        self.delay.is_some() && t >= self.quarantine && t.saturating_sub(self.last) < 180
    }
    fn ready(&self, t: u64) -> bool {
        self.good(t)
            && self.samples.len() >= 5
            && self.ok >= 90
            && self.samples.iter().rev().take(3).all(|s| s.1.is_some())
    }
}
fn interval(current: bool, warning: bool, backup: usize, saver: bool, failed: bool) -> u64 {
    if current {
        return if failed { 3 } else { 10 };
    }
    if warning && backup < 3 {
        return 5;
    }
    (if backup < 3 {
        30
    } else if backup < 10 {
        120
    } else {
        900
    }) * if saver { 2 } else { 1 }
}
#[derive(Default)]
struct Refresh {
    next: u64,
    delay: u64,
}
impl Refresh {
    fn due(&self, nodes: &[Node], t: u64, busy: bool) -> bool {
        !busy && t >= self.next && !nodes.is_empty() && nodes.iter().all(|n| n.fail >= 3)
    }
    fn schedule(&mut self, t: u64, online: bool) {
        if !online {
            self.next = t + 30;
            return;
        }
        self.delay = (self.delay * 2).clamp(300, 3600);
        self.next = t + self.delay;
    }
}
fn choose(
    nodes: &[Node],
    current: Option<usize>,
    pin: Option<usize>,
    t: u64,
    switched: u64,
    active: bool,
) -> Option<usize> {
    let best = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.good(t))
        .max_by_key(|(_, n)| (n.score, std::cmp::Reverse(n.delay)))
        .map(|(i, _)| i);
    if active && current.is_some_and(|i| nodes[i].fail < 3 && nodes[i].quarantine <= t) {
        return current;
    }
    if let Some(i) = pin.filter(|&i| nodes[i].good(t)) {
        return Some(i);
    }
    if let Some(i) = current {
        let cur = &nodes[i];
        if cur.fail < 3 && cur.quarantine <= t {
            if pin == Some(i) || cur.fail > 0 || t.saturating_sub(switched) < 300 {
                return current;
            }
            if let Some(b) = best {
                if nodes[b].score >= cur.score + 5
                    && nodes[b]
                        .samples
                        .iter()
                        .rev()
                        .take_while(|s| s.1.is_some())
                        .count()
                        >= 3
                {
                    return best;
                }
            }
            return current;
        }
    }
    best
}
pub enum Msg {
    Action(String, String, String),
    Result(u64, Track, usize, bool, Option<u64>),
    Entry(u64, Track, usize, u64, bool),
    Notice(String),
    Feed(R<Feed>),
    Exit,
}
pub struct Bridge {
    pub tx: Sender<Msg>,
    pub view: Arc<Mutex<Value>>,
}
#[derive(Default)]
struct Lane {
    nodes: Vec<Node>,
    current: Option<usize>,
    pin: Option<usize>,
    switched: u64,
    inflight: HashSet<usize>,
    pending: VecDeque<usize>,
    trend: VecDeque<(u64, Option<u64>)>,
    connections: Option<usize>,
    verify: bool,
    outage: Option<u64>,
    entry: EntryCheck,
}
#[derive(Default)]
struct EntryCheck {
    pending: Option<u64>,
    passed: Option<u64>,
    failures: u8,
    next: u64,
}
impl EntryCheck {
    fn valid(&self, t: u64) -> bool {
        self.failures == 0 && self.passed.is_some_and(|p| t.saturating_sub(p) < 90)
    }
    fn finish(&mut self, ticket: u64, success: bool, t: u64) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.pending = None;
        if success {
            self.passed = Some(t);
            self.failures = 0;
            self.next = t + 60;
        } else {
            self.passed = None;
            self.failures = self.failures.saturating_add(1);
            self.next = t + 4;
        }
        true
    }
}
impl Lane {
    fn reset(&mut self, running: bool, t: u64) {
        let pin = self.pin;
        let current = self.current.filter(|_| running);
        let mut nodes = std::mem::take(&mut self.nodes);
        for n in &mut nodes {
            n.reset_samples();
        }
        *self = Self {
            nodes,
            pin,
            current,
            switched: t,
            ..Self::default()
        };
        if running {
            self.scan()
        }
    }
    fn scan(&mut self) {
        self.pending = (0..self.nodes.len())
            .filter(|i| !self.inflight.contains(i))
            .collect();
        if let Some(i) = self.current.filter(|i| !self.inflight.contains(i)) {
            self.pending.retain(|&j| j != i);
            self.pending.push_front(i);
        }
    }
    fn live(&self, t: u64) -> bool {
        !self.verify && self.current.is_some_and(|i| self.nodes[i].good(t))
    }
    fn snapshot(&self, t: u64) -> Value {
        json!({"nodes":self.nodes,"current":self.current,"pin":self.pin,
            "inflight":self.inflight.len(),"pending":self.pending.len(),"connections":self.connections,
            "entryOk":self.entry.valid(t),"entryFailed":self.entry.failures>0,"checking":self.entry.pending.is_some(),
            "verifying":self.verify,"trend":self.trend,"ready":self.live(t) && self.nodes[self.current.unwrap()].ready(t)})
    }
    fn record(
        &mut self,
        track: Track,
        i: usize,
        reach: bool,
        ms: Option<u64>,
        t: u64,
    ) -> Option<String> {
        if !self.inflight.remove(&i) {
            return None;
        }
        let n = &mut self.nodes[i];
        let old = n.delay;
        n.record(reach, ms, t);
        if self.current != Some(i) {
            return None;
        }
        self.trend.push_back((t, ms));
        if self.trend.len() > 60 {
            self.trend.pop_front();
        }
        let verify = std::mem::take(&mut self.verify);
        let id = format!("{} · #{}", track.label(), i + 1);
        if ms.is_some() {
            return self.outage.take().map(|start| {
                format!(
                    "{id} 又能连上了。从第一次没连上到现在过了 {} 秒。",
                    t.saturating_sub(start)
                )
            });
        }
        self.outage.get_or_insert(t);
        if verify || n.fail == 3 {
            n.quarantine = t + 90;
            let why = if verify {
                "换过去后没连上"
            } else {
                "连续 3 次没连上"
            };
            return Some(format!("{id} {why}，先跳过它，正在找其他节点。"));
        }
        if n.fail != 1 {
            return None;
        }
        let why = if reach {
            "其他网站能打开，但这次没连上 ChatGPT"
        } else {
            "两个测试网站都没连上"
        };
        let last = old.map_or(String::new(), |d| format!("上次用时 {d} 毫秒。"));
        Some(format!("{id} {why}，正在重试。{last}"))
    }
    fn select(
        &mut self,
        api: &core::Api,
        track: Track,
        t: u64,
        owned: bool,
        device: bool,
    ) -> R<Option<String>> {
        let next = choose(
            &self.nodes,
            self.current,
            self.pin,
            t,
            self.switched,
            owned && self.connections != Some(0),
        );
        if next == self.current {
            return Ok(None);
        }
        let msg = if let Some(i) = next {
            api.select(track, &format!("N{i}"))?;
            format!(
                "选了 #{}，得分 {}，正在重新检查。",
                i + 1,
                self.nodes[i].score
            )
        } else {
            if device {
                api.select(track, "REJECT")?;
            }
            "暂时没有能用的节点，正在继续找。".into()
        };
        self.changed_node(next, t);
        Ok(Some(format!("{} · {msg}", track.label())))
    }
    fn changed_node(&mut self, next: Option<usize>, t: u64) {
        self.entry = EntryCheck::default();
        self.outage = None;
        self.trend.clear();
        self.current = next;
        self.switched = t;
        self.verify = next.is_some();
        if let Some(i) = next {
            self.trend.push_back((t, self.nodes[i].delay));
        }
    }
    fn warning(&self) -> bool {
        self.current.is_none_or(|i| self.nodes[i].fail > 0)
    }
    fn due(&self, t: u64, saver: bool) -> VecDeque<usize> {
        let mut order: Vec<_> = (0..self.nodes.len()).collect();
        order.sort_by_key(|&i| {
            std::cmp::Reverse((self.nodes[i].delay.is_some(), self.nodes[i].score))
        });
        let mut due = vec![];
        let mut backup = 0;
        let warning = self.warning();
        for i in order {
            let n = &self.nodes[i];
            let current = Some(i) == self.current;
            let rank = if Some(i) == self.pin { 0 } else { backup };
            if !current {
                backup += 1;
            }
            if self.inflight.contains(&i) {
                continue;
            }
            if current && self.verify {
                due.push(i);
                continue;
            }
            if n.quarantine > t && self.current.is_some() {
                continue;
            }
            if !self.pending.is_empty() && !(current || Some(i) == self.pin || warning && rank < 3)
            {
                continue;
            }
            let freq = interval(current, warning, rank, saver, n.fail > 0);
            let freq = if self.current.is_none() {
                freq.min(30)
            } else {
                freq
            };
            if n.last != 0 && t.saturating_sub(n.last) >= freq {
                due.push(i)
            }
        }
        due.sort_by_key(|&i| (Some(i) != self.current, self.nodes[i].last));
        due.into()
    }
}
struct Guard {
    db: Store,
    k: Option<Kernel>,
    tx: Sender<Msg>,
    view: Arc<Mutex<Value>>,
    lanes: [Lane; 2],
    cfg: Vec<Value>,
    owned: bool,
    epoch: u64,
    upstream: Option<win::Original>,
    codex: bool,
    until: u64,
    retry: u64,
    refresh: Refresh,
    busy: bool,
    queue: VecDeque<(String, String)>,
    error: String,
    blocked: bool,
    checked: u64,
    saver: bool,
    last_save: u64,
    last_tick: u64,
    route: Option<std::net::IpAddr>,
    route_checked: u64,
    staged: Option<Vec<Feed>>,
    automatic: bool,
    deferred: bool,
    turn: usize,
    diagnostics: Value,
    routes: Vec<(String, &'static str)>,
    ticket: u64,
    control_misses: u8,
}
impl Guard {
    fn new(tx: Sender<Msg>, view: Arc<Mutex<Value>>) -> Self {
        let loaded = Store::load();
        let error = loaded.as_ref().err().cloned().unwrap_or_default();
        let mut g = Self {
            db: loaded.unwrap_or_default(),
            k: None,
            tx,
            view,
            lanes: Default::default(),
            cfg: vec![],
            owned: false,
            epoch: 0,
            upstream: None,
            codex: false,
            until: 0,
            retry: 0,
            refresh: Refresh::default(),
            busy: false,
            queue: VecDeque::new(),
            blocked: !error.is_empty(),
            error,
            checked: 0,
            saver: false,
            last_save: now(),
            last_tick: 0,
            route: None,
            route_checked: 0,
            staged: None,
            automatic: false,
            deferred: false,
            turn: 0,
            diagnostics: Value::Null,
            routes: Vec::new(),
            ticket: 0,
            control_misses: 0,
        };
        g.rebuild();
        g
    }
    fn log(&mut self, text: impl Into<String>) {
        let t = now();
        self.db.history.push_front((t, text.into()));
        self.db.history.truncate(400);
        self.db
            .history
            .retain(|x| t.saturating_sub(x.0) < 30 * 86400);
        if !self.blocked {
            if let Err(e) = self.db.save() {
                self.error = e;
            }
        }
    }
    fn rebuild(&mut self) {
        let stats: HashMap<String, Quality> = std::fs::read(win::root().join("quality.bin"))
            .ok()
            .and_then(|bytes| win::crypt(&bytes, false).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        self.lanes = Default::default();
        self.cfg = sub::merge(&self.db.feeds);
        for (i, n) in self.cfg.iter_mut().enumerate() {
            let source = self
                .db
                .feeds
                .iter()
                .find(|f| f.nodes.contains(n))
                .map(|f| f.label.clone())
                .unwrap_or_default();
            let key = json!([source, n["type"], n["server"], n["port"], n["name"]]).to_string();
            for track in Track::ALL {
                // Keep the v0.2 key for Codex, never seed daily scores from it.
                let key = if track == Track::Codex {
                    key.clone()
                } else {
                    format!("daily:{key}")
                };
                let quality = stats
                    .get(&key)
                    .filter(|q| now().saturating_sub(q.updated) < 30 * 86400)
                    .cloned()
                    .unwrap_or_default();
                self.lanes[track as usize].nodes.push(Node {
                    name: n["name"].as_str().unwrap_or("节点").into(),
                    proto: n["type"].as_str().unwrap_or("").into(),
                    source: source.clone(),
                    key,
                    quality,
                    ..Default::default()
                });
            }
            n["name"] = json!(format!("N{i}"));
        }
    }
    fn save_quality(&mut self) {
        self.last_save = now();
        let stats: HashMap<_, _> = self
            .lanes
            .iter()
            .flat_map(|l| l.nodes.iter())
            .filter(|n| n.quality.checks > 0)
            .map(|n| (&n.key, &n.quality))
            .collect();
        if let Err(e) = win::crypt(&serde_json::to_vec(&stats).unwrap(), true)
            .and_then(|b| win::save("quality.bin", &b))
        {
            self.error = e;
        }
    }
    fn publish(&self) {
        let t = now();
        *self.view.lock().unwrap() = json!({"codex":self.codex,"remaining":if self.codex{0}else{self.until.saturating_sub(t)},"running":self.k.is_some(),"take":self.db.take,"owned":self.owned,"paused":self.db.paused,
 "diagnostics":self.diagnostics,"routes":self.routes,"saver":self.saver,"routing":self.db.routing,"core":core::path().is_some(),"busy":self.busy,"deferred":self.deferred,"startup":win::startup(),"history":self.db.history,"error":self.error,
 "lanes":{"codex":self.lanes[0].snapshot(t),"daily":self.db.routing.device().then(||self.lanes[1].snapshot(t))},
 "feeds":self.db.feeds.iter().map(|f|json!({"label":f.label,"kind":f.kind,"count":f.nodes.len(),"skipped":f.skipped,"updated":f.updated})).collect::<Vec<_>>()});
    }
    fn release(&mut self) -> R<()> {
        if self.owned {
            let result = win::restore()?;
            self.owned = false;
            self.routes.clear();
            for l in &mut self.lanes {
                l.connections = None;
            }
            self.log(result)
        }
        Ok(())
    }
    fn stop(&mut self) -> R<()> {
        self.release()?;
        self.routes.clear();
        if self.k.take().is_some() {
            self.save_quality();
            self.epoch += 1;
            self.last_tick = 0;
            self.route_checked = 0;
            self.checked = 0;
            self.control_misses = 0;
            self.upstream = None;
            for l in &mut self.lanes {
                l.reset(false, 0);
            }
            self.log("已停止测速，代理组件已关闭。");
        }
        Ok(())
    }
    fn apply_feeds(&mut self, feeds: Vec<Feed>) -> R<()> {
        let changed = sub::merge(&feeds) != sub::merge(&self.db.feeds);
        if changed {
            self.stop()?;
        }
        let old = std::mem::replace(&mut self.db.feeds, feeds);
        if let Err(e) = self.db.save() {
            self.db.feeds = old;
            return Err(e);
        }
        if changed {
            self.rebuild();
            self.save_quality();
            self.retry = 0
        }
        Ok(())
    }
    fn set_routing(&mut self, mut routing: Routing) -> R<()> {
        routing.validate()?;
        if routing == self.db.routing {
            return Ok(());
        }
        let scope_changed = self.db.routing.scope != routing.scope;
        self.stop()?;
        let old = std::mem::replace(&mut self.db.routing, routing);
        let take = self.db.take;
        if scope_changed {
            self.db.take = false;
        }
        if let Err(e) = self.db.save() {
            self.db.routing = old;
            self.db.take = take;
            return Err(e);
        }
        self.retry = 0;
        self.until = 0;
        self.refresh = Refresh::default();
        self.log(if scope_changed {
            "管理范围已更改，请重新开启代理。"
        } else {
            "已保存上网规则，新的连接会按新规则走。"
        });
        Ok(())
    }
    fn fetch_next(&mut self) {
        if let Some((url, label)) = self.queue.pop_front() {
            self.busy = true;
            let tx = self.tx.clone();
            let replacing = self.db.feeds.iter().any(|f| f.url == url);
            let routing = self.db.routing.clone();
            thread::spawn(move || {
                let result = sub::fetch(&url, label, routing.device()).and_then(|f| {
                    let mut nodes = f.nodes.clone();
                    for (i, n) in nodes.iter_mut().enumerate() {
                        n["name"] = json!(format!("N{i}"))
                    }
                    Kernel::validate(
                        core::config(nodes, None, "codex.exe", &routing),
                        if replacing { f.nodes.len() } else { 0 },
                        routing.device(),
                    )?;
                    Ok(f)
                });
                let _ = tx.send(Msg::Feed(result));
            });
        } else {
            self.busy = false
        }
    }
    fn update(&mut self, index: Option<usize>, automatic: bool) {
        self.automatic = automatic;
        for (i, f) in self.db.feeds.iter().enumerate() {
            if index.is_none_or(|x| x == i) {
                self.queue.push_back((f.url.clone(), f.label.clone()))
            }
        }
        self.fetch_next()
    }
    fn finish_batch(&mut self) -> R<()> {
        let Some(feeds) = self.staged.take() else {
            return Ok(());
        };
        self.deferred = false;
        self.apply_feeds(feeds)?;
        self.log("已检查并保存订阅。");
        Ok(())
    }
    fn apply(&mut self, msg: Msg) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        match msg {
            Msg::Action(op, a, b) => {
                let i = a.parse::<usize>().ok();
                if self.busy
                    && matches!(
                        op.as_str(),
                        "add" | "remove" | "update" | "scope" | "policy" | "rule" | "unrule"
                    )
                {
                    return Err("正在更新订阅，请等一下再试。".into());
                }
                self.error.clear();
                if self.deferred && matches!(op.as_str(), "add" | "remove" | "update") {
                    self.staged = None;
                    self.deferred = false;
                }
                match op.as_str() {
                    "scope" | "policy" | "rule" | "unrule" => {
                        let mut r = self.db.routing.clone();
                        if op != "scope" && !r.device() {
                            return Err("请先把管理范围改成整台电脑。".into());
                        }
                        match op.as_str() {
                            "scope" => {
                                r.scope = match a.as_str() {
                                    "codex" => Scope::Codex,
                                    "device" => Scope::Device,
                                    _ => return Err("请选择管理范围。".into()),
                                }
                            }
                            "policy" => {
                                r.policy = match a.as_str() {
                                    "smart" => Policy::Smart,
                                    "direct" => Policy::Direct,
                                    "proxy" => Policy::Proxy,
                                    _ => return Err("请选择默认上网方式。".into()),
                                }
                            }
                            "rule" => {
                                r.add(serde_json::from_str(&a).map_err(|_| "请检查规则内容。")?)?
                            }
                            _ => {
                                r.rules.remove(
                                    i.filter(|&j| j < r.rules.len())
                                        .ok_or("这条规则已经不在了。")?,
                                );
                            }
                        }
                        self.set_routing(r)?;
                    }
                    "add" => {
                        if self.db.feeds.len() >= 10 {
                            return Err("最多保存 10 个订阅".into());
                        }
                        let label = b.trim().chars().take(32).collect::<String>();
                        if label.is_empty() || label.contains("://") || label.contains('?') {
                            return Err("请输入简短的订阅名称".into());
                        }
                        let url = sub::subscription_url(&a)?.to_string();
                        if self
                            .db
                            .feeds
                            .iter()
                            .any(|f| f.url == url || f.label == label)
                        {
                            return Err("这个名称或链接已经用过了，请检查订阅列表。".into());
                        }
                        self.automatic = false;
                        self.queue.push_back((url, label));
                        self.fetch_next()
                    }
                    "update" => {
                        if !a.is_empty() && i.is_none_or(|j| j >= self.db.feeds.len()) {
                            return Err("找不到这条订阅。".into());
                        }
                        self.update(i, false)
                    }
                    "remove" => {
                        let mut feeds = self.db.feeds.clone();
                        feeds.remove(i.filter(|&i| i < feeds.len()).ok_or("订阅不存在")?);
                        self.apply_feeds(feeds)?;
                        self.log("已删除订阅");
                    }
                    "startup" => {
                        win::autostart(a == "true")?;
                        self.log(if a == "true" {
                            "以后登录 Windows 时会自动打开 Guardian。"
                        } else {
                            "以后登录 Windows 时不再自动打开 Guardian。"
                        })
                    }
                    "pause" => {
                        self.db.paused = !self.db.paused;
                        if self.db.paused {
                            self.stop()?
                        }
                        self.log(if self.db.paused {
                            "守护已暂停"
                        } else {
                            "已继续守护。"
                        })
                    }
                    "take" => {
                        let enable = a == "true";
                        if !enable {
                            self.release()?;
                        } else {
                            if self.cfg.is_empty() {
                                return Err("请先导入一条订阅。".into());
                            }
                            if core::path().is_none() {
                                return Err("请完整解压便携包，确认程序旁有 mihomo.exe。".into());
                            }
                            let original = win::previous()?;
                            original.upstream()?;
                            if !self.db.routing.device()
                                && self.k.is_some()
                                && self.upstream.as_ref() != Some(&original)
                            {
                                self.stop()?;
                            }
                            self.upstream = Some(original);
                            self.db.paused = false;
                        }
                        for lane in &mut self.lanes {
                            lane.entry = EntryCheck::default();
                        }
                        self.db.take = enable;
                        self.retry = 0;
                        self.log(if enable {
                            "正在检查代理，确认能连上后才会切换。"
                        } else {
                            "代理未开启，测速不会改变上网方式。"
                        })
                    }
                    "scan" | "pin" => {
                        let track = match b.as_str() {
                            "daily" if self.db.routing.device() => Track::Daily,
                            "codex" | "" => Track::Codex,
                            _ => return Err("这条线路现在不能用，请检查管理范围。".into()),
                        };
                        let lane = &mut self.lanes[track as usize];
                        if op == "scan" {
                            if self.k.is_none() {
                                return Err("还没开始测速，请先检查订阅和守护状态。".into());
                            }
                            lane.scan();
                            return Ok(());
                        }
                        if let Some(i) = i {
                            if !lane.nodes.get(i).is_some_and(|n| n.good(now())) {
                                return Err("这个节点最近还没测通，请先测一次。".into());
                            }
                        }
                        lane.pin = i;
                        self.log(if let Some(i) = i {
                            format!("{} · 优先用 #{}，连不上时会换一个。", track.label(), i + 1)
                        } else {
                            format!("{} · 已改回自动选节点。", track.label())
                        })
                    }
                    "clear" => {
                        self.db.history.clear();
                        self.db.save()?;
                    }
                    _ => return Err("没能完成这个操作，请重新打开浮窗。".into()),
                }
            }
            Msg::Notice(e) => return Err(e),
            Msg::Entry(epoch, track, i, ticket, success) => {
                let lane = &mut self.lanes[track as usize];
                let t = now();
                if epoch != self.epoch
                    || !self.db.take
                    || lane.current != Some(i)
                    || !lane.entry.finish(ticket, success, t)
                {
                    return Ok(());
                }
                if !success && lane.entry.failures >= 3 {
                    lane.nodes[i].quarantine = t + 90;
                    lane.nodes[i].fail = 3;
                    self.log(format!(
                        "{} · #{} 通过代理连续 3 次没连上，正在找其他节点。",
                        track.label(),
                        i + 1
                    ));
                } else if !success && lane.entry.failures == 1 {
                    self.log(format!("{} · 通过代理没连上，正在重试。", track.label()));
                }
            }
            Msg::Result(epoch, track, i, reach, ms) => {
                if self.epoch == epoch {
                    if let Some(msg) = self.lanes[track as usize].record(track, i, reach, ms, now())
                    {
                        self.log(msg);
                    }
                }
            }
            Msg::Feed(result) => {
                let r = result.map(|feed| {
                    let list = self.staged.get_or_insert_with(|| self.db.feeds.clone());
                    if let Some(f) = list.iter_mut().find(|f| f.url == feed.url) {
                        *f = feed
                    } else {
                        list.push(feed)
                    }
                });
                self.fetch_next();
                if !self.busy {
                    if self.automatic
                        && self.active_connections()
                        && self
                            .staged
                            .as_ref()
                            .is_some_and(|list| sub::merge(list) != sub::merge(&self.db.feeds))
                    {
                        self.deferred = true;
                        self.log("新节点已下载。还有连接在用，等空闲再换。");
                    } else {
                        self.finish_batch()?;
                    }
                }
                r?;
            }
            Msg::Exit => {}
        }
        Ok(())
    }
    fn active_connections(&self) -> bool {
        self.owned
            && self
                .lanes
                .iter()
                .any(|l| l.current.is_some() && l.connections != Some(0))
    }
    fn tick(&mut self) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        let t = now();
        let apps = win::watched_apps();
        if let Some(apps) = &apps {
            self.codex = apps.values().any(|&name| name == "codex");
        }
        self.diagnostics = diagnostics::snapshot(
            apps.as_ref(),
            self.upstream.as_ref(),
            self.k.as_ref().map(Kernel::pid),
        );
        if self.codex {
            self.until = t + 60
        }
        let device = self.db.routing.device();
        let count = if device { 2 } else { 1 };
        if self.deferred && !self.active_connections() {
            self.finish_batch()?;
        }
        if self.db.paused || self.cfg.is_empty() || (!device && t >= self.until) {
            return self.stop();
        }
        if self.owned && !win::Original::read()?.owned() {
            self.db.take = false;
            self.owned = false;
            self.routes.clear();
            for l in &mut self.lanes {
                l.connections = None;
            }
            self.db.save()?;
            win::restore()?;
            self.log("Windows 已改用其他设置，Guardian 不会覆盖它。");
            // Keep the listener alive for clients which cached our port.
            return Err("系统代理已变，请先保留原代理，在「连接检查」确认后再开启。".into());
        }
        if self.k.as_mut().is_some_and(|k| !k.alive()) {
            self.stop()?;
            self.retry = t + 5;
            return Err("代理组件意外关闭了，5 秒后再试。".into());
        }
        if self.k.is_none() {
            if t < self.retry {
                return Ok(());
            }
            self.retry = t + 30;
            let orig = win::Original::read()?;
            if self.db.take && self.upstream.as_ref().is_some_and(|p| p != &orig) {
                self.db.take = false;
                self.db.save()?;
                self.retry = 0;
                return Err("Windows 的代理刚发生变化，请检查后重新开启。".into());
            }
            let up = orig.upstream().ok().flatten();
            self.k = Some(Kernel::run(core::config(
                self.cfg.clone(),
                up,
                "codex.exe",
                &self.db.routing,
            ))?);
            self.upstream = Some(orig);
            for l in &mut self.lanes[..count] {
                l.scan();
            }
            self.error.clear();
            self.log(if device {
                "正在分别为日常上网和 Codex 测速。"
            } else {
                "Codex 已打开，正在逐个检查节点。"
            });
        }
        let resumed = self.last_tick != 0 && t.saturating_sub(self.last_tick) > 25;
        self.last_tick = t;
        if resumed || t.saturating_sub(self.route_checked) >= 10 {
            self.saver = win::saver();
            let route = win::route_hint();
            if resumed || (self.route_checked != 0 && route != self.route) {
                // Ignore late replies from the old network, even for the same node id.
                self.epoch += 1;
                self.routes.clear();
                for l in &mut self.lanes[..count] {
                    l.reset(true, t);
                }
                self.log("电脑刚唤醒或换了网络，正在重新测速。");
            }
            self.route_checked = t;
            self.route = route;
        }
        if t.saturating_sub(self.last_save) >= 180 {
            self.save_quality();
        }
        let api = self.k.as_ref().unwrap().api.clone();
        if self.owned && t >= self.checked + 5 {
            self.checked = t;
            if let Some(sample) = api.connections() {
                self.control_misses = 0;
                self.routes = sample.routes;
                for (l, n) in self.lanes.iter_mut().zip(sample.counts) {
                    l.connections = Some(n);
                }
            } else {
                self.routes.clear();
                for l in &mut self.lanes {
                    l.connections = None;
                }
                self.control_misses += 1;
                if self.control_misses >= 3 {
                    self.stop()?;
                    self.retry = t + 5;
                    return Err("代理组件连续 3 次没有回应，5 秒后再试。".into());
                }
            }
        }
        for &track in &Track::ALL[..count] {
            match self.lanes[track as usize].select(&api, track, t, self.owned, device) {
                Ok(Some(msg)) => self.log(msg),
                Ok(None) => {}
                Err(e) => {
                    self.stop()?;
                    self.retry = t + 5;
                    return Err(e);
                }
            }
        }
        let lanes = &self.lanes[..count];
        if lanes.iter().all(|l| l.current.is_none()) {
            self.release()?;
        }
        if self.lanes[..count].iter().all(|l| l.live(t)) {
            self.refresh = Refresh::default();
        }
        if self.db.take {
            for &track in &Track::ALL[..count] {
                let l = &mut self.lanes[track as usize];
                if !l.live(t) || l.entry.pending.is_some() || t < l.entry.next {
                    continue;
                }
                let i = l.current.unwrap();
                self.ticket += 1;
                let ticket = self.ticket;
                l.entry.pending = Some(ticket);
                let (tx, api, epoch) = (self.tx.clone(), api.clone(), self.epoch);
                thread::spawn(move || {
                    let ok = api.check_entry(track, &format!("N{i}"));
                    let _ = tx.send(Msg::Entry(epoch, track, i, ticket, ok));
                });
            }
        }
        if self.db.take && !self.owned && ready_to_take(&self.lanes[..count], t) {
            if self.diagnostics["entry"] != true {
                return Err("没有确认 17897 是 Guardian 的入口，已保留当前网络。".into());
            }
            let orig = self.upstream.as_ref().unwrap();
            if win::Original::read()? != *orig {
                self.db.take = false;
                self.db.save()?;
                self.stop()?;
                self.retry = 0;
                return Err("Windows 的代理刚发生变化，请先保留原代理，再重新开启。".into());
            }
            if let Err(e) = orig.take() {
                self.db.take = false;
                self.db.save()?;
                return Err(e);
            }
            self.owned = true;
            self.diagnostics["mode"] = json!("guardian");
            self.error.clear();
            self.checked = 0;
            self.log(if device {
                "已开始管理整台电脑上使用系统代理的应用。"
            } else {
                "Guardian 已开始为 Codex 管理网络。"
            });
        }
        if self.lanes[..count].iter().any(|l| {
            l.current.is_none() && self.refresh.due(&l.nodes, t, self.busy || self.deferred)
        }) {
            self.refresh.schedule(t, self.route.is_some());
            if self.route.is_none() {
                if self
                    .db
                    .history
                    .front()
                    .is_none_or(|(_, s)| !s.contains("电脑似乎没联网"))
                {
                    self.log("电脑似乎没联网，稍后再更新订阅。");
                }
            } else {
                self.log("有一条线路的所有节点都连续 3 次没连上，正在更新订阅。");
                self.update(None, true);
            }
        }
        let lanes = &mut self.lanes[..count];
        let limit = if self.saver && !lanes.iter().any(Lane::warning) {
            3
        } else {
            6
        };
        let active: usize = lanes.iter().map(|l| l.inflight.len()).sum();
        if active >= limit {
            return Ok(());
        }
        let mut due: Vec<_> = lanes.iter().map(|l| l.due(t, self.saver)).collect();
        for _ in active..limit {
            let Some((j, i)) = (0..count).find_map(|offset| {
                let j = (self.turn + offset) % count;
                let i = due[j]
                    .pop_front()
                    .or_else(|| lanes[j].pending.pop_front())?;
                Some((j, i))
            }) else {
                break;
            };
            self.turn = (j + 1) % count;
            let lane = &mut lanes[j];
            if !lane.inflight.insert(i) {
                continue;
            }
            lane.pending.retain(|&x| x != i);
            let track = Track::ALL[j];
            let api = api.clone();
            let tx = self.tx.clone();
            let epoch = self.epoch;
            thread::spawn(move || {
                let (ok, ms) = api.probe(track, &format!("N{i}"));
                let _ = tx.send(Msg::Result(epoch, track, i, ok, ms));
            });
        }
        Ok(())
    }
    fn fail(&mut self, e: String) {
        if self.error != e {
            self.error = e.clone();
            self.log(e)
        }
    }
}
fn ready_to_take(lanes: &[Lane], t: u64) -> bool {
    !lanes.is_empty() && lanes.iter().all(|l| l.live(t) && l.entry.valid(t))
}
pub fn launch(app: tauri::AppHandle, inbox: std::path::PathBuf) -> Bridge {
    let (tx, rx) = channel();
    let view = Arc::new(Mutex::new(Value::Null));
    let bridge = Bridge {
        tx: tx.clone(),
        view: view.clone(),
    };
    thread::spawn(move || {
        let mut g = Guard::new(tx, view);
        if let Err(e) = win::restore() {
            g.error = e;
            g.blocked = true;
        }
        let mut last = 0;
        let mut last_upgrade = None;
        loop {
            let t = now();
            let message =
                if t != last && crate::startup::upgrade_requested(&inbox, &mut last_upgrade) {
                    Ok(Msg::Exit)
                } else {
                    if t != last {
                        last = t;
                        if win::root().join("show").exists() {
                            let _ = std::fs::remove_file(win::root().join("show"));
                            crate::show(&app);
                        }
                        if let Err(e) = g.tick() {
                            g.fail(e)
                        }
                        g.publish();
                    }
                    rx.recv_timeout(Duration::from_millis(300))
                };
            match message {
                Ok(Msg::Exit) | Err(RecvTimeoutError::Disconnected) => {
                    if let Err(e) = g.stop() {
                        g.fail(e);
                        g.publish();
                        crate::show(&app);
                        continue;
                    }
                    app.exit(0);
                    break;
                }
                Ok(m) => {
                    if let Err(e) = g.apply(m) {
                        g.fail(e)
                    }
                    g.publish();
                }
                _ => {}
            }
        }
    });
    bridge
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_feed_matches_refresh_url() {
        let db = Store::decode(br#"{"feeds":[{"url":"https://EXAMPLE.org:443/sub?q=a%2Fb#title","label":"demo","kind":"URI","nodes":[],"skipped":0,"updated":0}],"paused":false,"take":false,"history":[]}"#).unwrap();
        assert_eq!(db.feeds[0].url, "https://example.org/sub?q=a%2Fb");
        assert_eq!(db.routing.scope, Scope::Codex);
        assert_eq!(Store::default().routing.scope, Scope::Device);
    }
    #[test]
    fn old_records_are_readable_and_stable_after_another_restart() {
        let cases = [
            (
                "#1 预警：辅助站可达，目标站未通过，上次 82 ms",
                "其他网站能打开，但这次没连上 ChatGPT，正在重试。上次用时 82 毫秒。",
            ),
            (
                "#1 预警：目标站和辅助站均未通过，上次 82 ms",
                "两个测试网站都没连上，正在重试。上次用时 82 毫秒。",
            ),
            (
                "#1 目标站探测恢复，耗时 8 秒",
                "又能连上了。从第一次没连上到现在过了 8 秒。",
            ),
            (
                "#1 连续失败 3 次，暂时隔离并寻找备用线路",
                "连续 3 次没连上，先跳过它，正在找其他节点。",
            ),
            (
                "#1 切换复测未通过，暂时隔离并寻找备用线路",
                "换过去后没连上，先跳过它，正在找其他节点。",
            ),
        ];
        let saved = json!({"feeds":[],"paused":false,"take":false,"history":cases.map(|(text,_)|(42,text))});
        let db = Store::decode(saved.to_string().as_bytes()).unwrap();
        for ((timestamp, text), (_, expected)) in db.history.iter().zip(cases) {
            assert_eq!(*timestamp, 42);
            assert_eq!(text, &format!("Codex · #1 {expected}"));
        }
        let again = Store::decode(&serde_json::to_vec(&db).unwrap()).unwrap();
        assert_eq!(again.history, db.history);
    }
    #[test]
    fn a_new_node_does_not_inherit_the_last_outage() {
        let mut lane = Lane {
            nodes: vec![Node::default(), Node::default()],
            current: Some(0),
            ..Default::default()
        };
        lane.inflight.insert(0);
        assert!(lane
            .record(Track::Codex, 0, false, None, 10)
            .unwrap()
            .contains("正在重试"));
        lane.changed_node(Some(1), 12);
        lane.inflight.insert(1);
        assert_eq!(lane.record(Track::Codex, 1, true, Some(55), 15), None);
        lane.inflight.insert(1);
        lane.record(Track::Codex, 1, false, None, 20);
        lane.inflight.insert(1);
        assert!(lane
            .record(Track::Codex, 1, true, Some(72), 28)
            .unwrap()
            .ends_with("过了 8 秒。"));
    }
    #[test]
    fn refresh_waits_for_all_nodes_and_backs_off() {
        let mut r = Refresh::default();
        let mut nodes = [Node::default(), Node::default()];
        assert!(!r.due(&[], 0, false));
        nodes[0].fail = 3;
        nodes[1].fail = 2;
        assert!(!r.due(&nodes, 0, false));
        nodes[1].fail = 3;
        assert!(!r.due(&nodes, 0, true));
        assert!(r.due(&nodes, 0, false));
        r.schedule(0, false);
        assert!(!r.due(&nodes, 29, false));
        let mut t = 30;
        for wait in [300, 600, 1200, 2400, 3600, 3600] {
            assert!(r.due(&nodes, t, false));
            r.schedule(t, true);
            t += wait;
            assert!(!r.due(&nodes, t - 1, false));
        }
        let reset = Refresh::default();
        assert!(reset.due(&nodes, t - 1, false));
    }
    #[test]
    fn route_change_only_retains_long_term_quality() {
        let mut n = Node::default();
        n.record(true, Some(20), 1);
        n.record(true, Some(90), 2);
        assert_eq!(n.jitter, 70);
        n.reset_samples();
        assert!(!n.good(3));
        assert_eq!((n.jitter, n.ok, n.score, n.quality.passes), (0, 0, 0, 2));
        n.record(true, Some(150), 4);
        assert_eq!(n.jitter, 0);
        assert!(!n.ready(4));
    }
    #[test]
    fn cooldown_and_failover() {
        let mut nodes = [Node::default(), Node::default()];
        for _ in 0..5 {
            nodes[0].record(true, Some(1500), 500);
            nodes[1].record(true, Some(50), 500)
        }
        assert_eq!(choose(&nodes, Some(0), None, 501, 400, false), Some(0));
        assert_eq!(choose(&nodes, Some(0), None, 501, 100, false), Some(1));
        assert_eq!(choose(&nodes, Some(0), None, 501, 100, true), Some(0));
        assert_eq!(choose(&nodes, Some(0), Some(1), 501, 100, true), Some(0));
        assert_eq!(choose(&nodes, Some(0), Some(1), 501, 100, false), Some(1));
        assert_eq!(choose(&nodes, Some(0), Some(0), 501, 100, false), Some(0));
        for i in 1..=3 {
            nodes[0].record(false, None, 502);
            assert_eq!(
                choose(&nodes, Some(0), Some(0), 503, 500, true),
                Some(if i == 3 { 1 } else { 0 })
            )
        }
        assert_eq!(choose(&nodes, Some(0), None, 1000, 500, false), None);
    }
    #[test]
    fn both_routes_need_recent_entry_checks_for_the_same_selection() {
        let mut lanes = [Lane::default(), Lane::default()];
        for l in &mut lanes {
            l.nodes.push(Node::default());
            l.nodes[0].record(true, Some(100), 100);
            l.current = Some(0);
            l.entry.pending = Some(42);
        }
        assert!(!ready_to_take(&lanes, 100));
        assert!(lanes[1].entry.finish(42, true, 101));
        assert!(!ready_to_take(&lanes, 101));
        assert!(!lanes[0].entry.finish(41, true, 101));
        assert!(lanes[0].entry.finish(42, true, 101));
        assert!(ready_to_take(&lanes, 101));
        assert!(!ready_to_take(&lanes, 191));
        lanes[0].entry.pending = Some(43);
        lanes[0].changed_node(None, 102);
        assert!(!lanes[0].entry.finish(43, true, 103));
        assert!(!ready_to_take(&lanes, 103));
    }
    #[test]
    fn saver_and_warning() {
        assert_eq!(interval(true, false, 0, true, false), 10);
        assert_eq!(interval(true, true, 0, true, true), 3);
        assert_eq!(interval(false, false, 2, false, false), 30);
        assert_eq!(interval(false, false, 3, true, false), 240);
        assert_eq!(interval(false, false, 10, false, false), 900);
        assert_eq!(interval(false, true, 2, true, false), 5);
    }
    #[test]
    fn history_is_not_a_fresh_probe() {
        let mut n = Node::default();
        for t in 1..301 {
            n.record(true, Some(82), t);
        }
        let quality: Quality =
            serde_json::from_slice(&serde_json::to_vec(&n.quality).unwrap()).unwrap();
        assert_eq!(quality.weight(), 10.);
        let fresh = Node {
            quality,
            ..Default::default()
        };
        assert!(!fresh.good(301));
        assert!(!fresh.ready(301));
        assert!(!serde_json::to_string(&fresh).unwrap().contains("\"key\""));
    }
    #[test]
    fn recommendation_needs_fresh_consistent_samples() {
        let mut n = Node::default();
        for t in 1..=4 {
            n.record(true, Some(85), t);
        }
        assert!(!n.ready(4));
        n.record(true, Some(80), 5);
        assert!(n.ready(5));
        assert!(!n.ready(185));
        for t in 6..=10 {
            n.record(true, Some(85), t);
        }
        n.record(true, None, 11);
        n.record(true, Some(85), 12);
        assert!(!n.ready(12));
        for t in 13..=14 {
            n.record(true, Some(85), t);
        }
        assert!(n.ready(14));
    }
    #[test]
    fn quarantine_skips_cooldown() {
        let mut nodes = [Node::default(), Node::default()];
        for n in &mut nodes {
            n.record(true, Some(50), 90);
        }
        nodes[0].quarantine = 170;
        assert_eq!(choose(&nodes, Some(0), Some(0), 100, 99, true), Some(1));
    }
}

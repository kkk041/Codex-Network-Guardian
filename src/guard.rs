use crate::{
    core::{self, Kernel},
    diagnostics, now,
    provider::Provider,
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
    feeds: Vec<Feed>,
    // A 0.5 system-proxy opt-in is not permission to probe the model provider.
    #[serde(default, rename = "dedicated_enabled")]
    enabled: bool,
    #[serde(default)]
    history: VecDeque<(u64, String)>,
}
impl Store {
    fn load() -> R<Self> {
        let path = win::root().join("focus.bin");
        let legacy = !path.try_exists().map_err(|_| "无法检查守护设置。")?;
        let path = if legacy {
            win::root().join("settings.bin")
        } else {
            path
        };
        if !path.try_exists().map_err(|_| "无法检查已保存的订阅。")? {
            return Ok(Self::default());
        }
        let bytes = std::fs::read(path).map_err(|_| "打不开已保存的订阅，请检查文件权限。")?;
        let db = Self::decode(&win::crypt(&bytes, false)?, legacy)?;
        if legacy {
            db.save()?;
        }
        Ok(db)
    }
    fn decode(bytes: &[u8], legacy: bool) -> R<Self> {
        let raw: Value =
            serde_json::from_slice(bytes).map_err(|_| "读不懂已保存的设置，暂时不会改动它们。")?;
        let old_contract = legacy || raw.get("dedicated_enabled").is_none();
        let mut db: Self =
            serde_json::from_value(raw).map_err(|_| "读不懂已保存的设置，暂时不会改动它们。")?;
        if old_contract {
            // The old opt-in covered a different routing contract. Keep its file
            // intact for rollback and never inherit it as permission to switch.
            db.enabled = false;
            db.history.clear();
        }
        for feed in &mut db.feeds {
            feed.url = sub::subscription_url(&feed.url)?.to_string();
        }
        Ok(db)
    }
    fn save(&self) -> R<()> {
        win::save(
            "focus.bin",
            &win::crypt(&serde_json::to_vec(self).unwrap(), true)?,
        )
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Quality {
    checks: u32,
    passes: u32,
    updated: u64,
    #[serde(default)]
    median: u64,
    #[serde(default)]
    p95: u64,
    #[serde(default)]
    jitter: u64,
    #[serde(default)]
    score: u32,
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
            (5. * self.samples.iter().filter(|x| x.0).count() as f64 / total
                + 50. * success
                + 15. / (1. + self.jitter as f64 / 100.)
                + 20. / (1. + avg / 400.)
                + self.quality.weight()
                - if delays.len() == 1 { 6. } else { 0. }
                - if self.slow() { 10. } else { 0. })
            .round() as u32
        };
        self.quality.score = self.score;
        if !delays.is_empty() {
            let mut sorted = delays;
            sorted.sort_unstable();
            self.quality.median = sorted[sorted.len() / 2];
            self.quality.p95 = sorted[(sorted.len() * 95).div_ceil(100) - 1];
            self.quality.jitter = self.jitter;
        }
    }
    fn slow(&self) -> bool {
        self.samples.len() >= 3
            && self
                .samples
                .iter()
                .rev()
                .take(3)
                .all(|s| s.1.is_some_and(|d| d >= 1000))
    }
    fn good(&self, t: u64) -> bool {
        self.delay.is_some() && t >= self.quarantine && t.saturating_sub(self.last) < 180
    }
    fn ready(&self, t: u64) -> bool {
        self.good(t)
            && !self.slow()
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
fn decide(
    nodes: &[Node],
    current: Option<usize>,
    t: u64,
    switched: u64,
    active: bool,
) -> (Option<usize>, &'static str) {
    let slow = current.is_some_and(|i| nodes[i].good(t) && nodes[i].slow());
    let best = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.good(t))
        .filter(|(_, n)| !slow || current.is_some_and(|i| n.delay < nodes[i].delay))
        .max_by_key(|(_, n)| {
            (
                n.ready(t),
                n.samples
                    .iter()
                    .rev()
                    .take(2)
                    .filter(|s| s.1.is_some())
                    .count(),
                n.score,
                std::cmp::Reverse(n.delay),
            )
        })
        .map(|(i, _)| i);
    let Some(i) = current else {
        return (best, "正在找能用的线路");
    };
    let cur = &nodes[i];
    if cur.fail >= 3 || cur.quarantine > t {
        return (best, "连续失败，正在找备用线路");
    }
    if cur.fail > 0 || !cur.good(t) {
        return (current, "正在复测当前线路");
    }
    let better = best.is_some_and(|b| nodes[b].ready(t) && nodes[b].score >= cur.score + 5);
    if !better {
        return (
            current,
            if slow {
                "连续偏慢，正在复测备用线路"
            } else {
                "暂无明显更稳的线路"
            },
        );
    }
    if active {
        return (current, "有更优线路，等传输空闲");
    }
    if t.saturating_sub(switched) < if slow { 120 } else { 300 } {
        return (current, "刚选过线路，先观察一下");
    }
    (best, "正在为新连接换线")
}
#[cfg(test)]
fn choose(
    nodes: &[Node],
    current: Option<usize>,
    t: u64,
    switched: u64,
    active: bool,
) -> Option<usize> {
    decide(nodes, current, t, switched, active).0
}
// Short gaps between turns, failed control queries and app starts aren't idle.
#[derive(Default)]
struct Activity {
    count: Option<usize>,
    idle_since: Option<u64>,
    last_seen: Option<u64>,
    flows: Vec<(String, u64, u64)>,
    sampled: Option<u64>,
    quiet_since: Option<u64>,
}
impl Activity {
    // A quiet tunnel permits changing the selector, never replacing the kernel.
    fn sample(&mut self, traffic: Option<&core::Traffic>, t: u64) {
        let gap = self.sampled.is_none_or(|last| t < last || t - last > 3);
        if gap {
            self.idle_since = None;
        }
        self.observe(traffic.map(|s| s.busy), t);
        let Some(s) = traffic
            .filter(|s| s.flows.len() == s.busy && !s.flows.windows(2).any(|f| f[0].0 == f[1].0))
        else {
            self.sampled = None;
            self.quiet_since = None;
            return;
        };
        if gap || self.flows != s.flows {
            self.quiet_since = Some(t);
            self.flows.clone_from(&s.flows);
        }
        self.sampled = Some(t);
    }
    fn transferring(&self, t: u64) -> bool {
        self.sampled != Some(t)
            || self
                .quiet_since
                .is_none_or(|since| t.saturating_sub(since) < 20)
    }
    fn observe(&mut self, count: Option<usize>, t: u64) {
        self.count = count;
        if count == Some(0) {
            self.idle_since.get_or_insert(t);
        } else {
            self.idle_since = None;
        }
        if count.is_some_and(|n| n > 0) {
            self.last_seen = Some(t);
        }
    }
    fn busy(&self, t: u64) -> bool {
        self.idle_since
            .is_none_or(|since| t.saturating_sub(since) < 20)
    }
}
pub enum Msg {
    Action(String, String, String),
    Result(u64, usize, Option<core::Probe>),
    Entry(u64, usize, u64, Option<u16>),
    Dns(u64, bool),
    Launch(u64, usize, R<std::path::PathBuf>),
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
    started: Option<u64>,
    reason: &'static str,
    current: Option<usize>,
    switched: u64,
    inflight: HashSet<usize>,
    pending: VecDeque<usize>,
    trend: VecDeque<(u64, Option<u64>)>,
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
    fn confirmation(
        &self,
        previous: Option<u64>,
        traffic: Option<&core::Traffic>,
        entry: bool,
        t: u64,
    ) -> Option<u64> {
        if !entry {
            return None;
        }
        let current = self.current?;
        let routes = &traffic?.confirmed;
        if routes.contains(&current) {
            return Some(t);
        }
        if !routes.is_empty() {
            return None;
        }
        // An empty sample can be normal between requests. The UI ages this into idle.
        previous.filter(|&at| at <= t)
    }
    fn defer_probe(&mut self, i: usize) {
        self.inflight.remove(&i);
        if !self.pending.contains(&i) {
            self.pending.push_back(i)
        }
    }
    fn reset(&mut self, running: bool, t: u64) {
        let current = self.current.filter(|_| running);
        let mut nodes = std::mem::take(&mut self.nodes);
        for n in &mut nodes {
            n.reset_samples();
        }
        *self = Self {
            nodes,
            current,
            switched: if current.is_some() { t } else { 0 },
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
        // Interleave six sections of the subscription instead of testing one region first.
        let stride = self.nodes.len().div_ceil(6).max(1);
        self.pending.make_contiguous().sort_by_key(|&i| {
            let q = &self.nodes[i].quality;
            (
                std::cmp::Reverse(q.score),
                q.p95,
                q.jitter,
                i % stride,
                i / stride,
            )
        });
        if let Some(i) = self.current.filter(|i| !self.inflight.contains(i)) {
            self.pending.retain(|&j| j != i);
            self.pending.push_front(i);
        }
    }
    fn live(&self, t: u64) -> bool {
        !self.verify && self.current.is_some_and(|i| self.nodes[i].good(t))
    }
    fn snapshot(&self, t: u64) -> Value {
        let current = self.current.map(|i| &self.nodes[i]);
        json!({"node":current.map(|n|&n.name),"delay":current.filter(|n|n.good(t)).and_then(|n|n.delay),
            "reason":self.reason,"slow":current.is_some_and(|n|n.good(t)&&n.slow()),
            "backups":self.nodes.iter().enumerate().filter(|(i,n)|Some(*i)!=self.current && n.ready(t)).count(),
            "quality":current.filter(|n|!n.samples.is_empty()).map(|n|json!({"score":n.score,"jitter":n.jitter,"ok":n.ok,"count":n.samples.len(),"median":n.quality.median,"p95":n.quality.p95})),
            "last":current.map(|n|n.last),"total":self.nodes.len(),"tested":self.nodes.iter().filter(|n|n.last>0).count(),
            "available":self.nodes.iter().filter(|n|n.good(t)).count(),"verified":self.live(t)&&self.entry.valid(t),
            "allFailed":!self.nodes.is_empty() && self.nodes.iter().all(|n| n.fail >= 3),
            "retrying":self.entry.failures>0||current.is_some_and(|n|n.fail>0),"trend":self.trend,
            "stable":self.live(t)&&current.is_some_and(|n|n.ready(t))})
    }
    fn record(&mut self, i: usize, reach: bool, ms: Option<u64>, t: u64) -> Option<String> {
        if !self.inflight.remove(&i) {
            return None;
        }
        let n = &mut self.nodes[i];
        let old = n.delay;
        let was_slow = n.slow();
        n.record(reach, ms, t);
        if self.current != Some(i) {
            return None;
        }
        self.trend.push_back((t, ms));
        if self.trend.len() > 60 {
            self.trend.pop_front();
        }
        self.verify = false;
        let id = format!("线路 #{}", i + 1);
        if !was_slow && n.slow() {
            return Some(format!("{id} 连续 3 次超过或达到 1 秒，正在复测备用线路。"));
        }
        if ms.is_some() {
            return self.outage.take().map(|start| {
                format!(
                    "{id} 又能连上了。从第一次没连上到现在过了 {} 秒。",
                    t.saturating_sub(start)
                )
            });
        }
        self.outage.get_or_insert(t);
        if n.fail == 3 {
            return Some(format!("{id} 连续 3 次没连上，正在找备用线路。"));
        }
        if n.fail != 1 {
            return None;
        }
        let why = "这次没连上模型服务商";
        let last = old.map_or(String::new(), |d| format!("上次用时 {d} 毫秒。"));
        Some(format!("{id} {why}，正在重试。{last}"))
    }
    fn candidate(&mut self, t: u64, busy: bool) -> Option<usize> {
        if self.entry.failures > 0
            && self
                .current
                .is_some_and(|i| self.nodes[i].fail < 3 && self.nodes[i].quarantine <= t)
        {
            self.reason = "正在重试专属入口";
            return self.current;
        }
        let (next, reason) = decide(&self.nodes, self.current, t, self.switched, busy);
        self.reason = reason;
        if self.current.is_none()
            && self.switched == 0
            && t.saturating_sub(*self.started.get_or_insert(t)) < 12
        {
            let tested = self.nodes.iter().filter(|n| n.last != 0).count();
            let mut good: Vec<_> = self.nodes.iter().filter(|n| n.good(t)).collect();
            good.sort_by_key(|n| std::cmp::Reverse((!n.slow(), n.score)));
            let pending = good
                .iter()
                .take(3)
                .any(|n| n.samples.iter().rev().nth(1).is_none_or(|s| s.1.is_none()));
            if tested < self.nodes.len().min(12) || pending {
                self.reason = "正在分批比较并复测线路";
                return None;
            }
        }
        next
    }
    fn select(&mut self, api: &core::Api, t: u64, busy: bool) -> R<Option<String>> {
        let next = self.candidate(t, busy);
        if next == self.current {
            return Ok(None);
        }
        let name = next.map_or_else(|| "REJECT".into(), |i| format!("N{i}"));
        if let Err(e) = api.select(&name) {
            self.reason = "没能切换，稍后再试";
            return Err(e);
        }
        let msg = if let Some(i) = next {
            format!("选了线路 #{}，正在确认能否连通。", i + 1)
        } else {
            "暂时没有能用的线路，正在继续找。".into()
        };
        self.changed_node(next, t);
        Ok(Some(msg))
    }
    fn changed_node(&mut self, next: Option<usize>, t: u64) {
        self.reason = if next.is_some() {
            "正在确认新线路"
        } else {
            "正在找备用线路"
        };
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
        self.entry.failures > 0
            || self
                .current
                .is_none_or(|i| self.nodes[i].fail > 0 || self.nodes[i].slow())
    }
    fn due(&self, t: u64, saver: bool) -> VecDeque<usize> {
        let mut order: Vec<_> = (0..self.nodes.len()).collect();
        order.sort_by_key(|&i| {
            let n = &self.nodes[i];
            std::cmp::Reverse((n.good(t), !n.slow(), n.score))
        });
        let mut due = vec![];
        let mut backup = 0;
        let warning = self.warning();
        for i in order {
            let n = &self.nodes[i];
            let current = Some(i) == self.current;
            let rank = backup;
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
            if n.quarantine > t {
                continue;
            }
            let build_backup =
                !current && rank < 3 && n.good(t) && !n.slow() && n.samples.len() < 5;
            if !self.pending.is_empty() && !(current || rank < 3 && n.good(t)) {
                continue;
            }
            let freq = interval(current, warning, rank, saver, n.fail > 0);
            let freq = if build_backup {
                if self.current.is_none() {
                    2
                } else {
                    5
                }
            } else if current && warning {
                freq.min(5)
            } else if self.current.is_none() {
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
    lane: Lane,
    activity: Activity,
    cfg: Vec<Value>,
    provider: Provider,
    dns: Option<bool>,
    dns_next: u64,
    read_next: u64,
    backoff: u64,
    last_confirmed: Option<u64>,
    codex_pids: HashSet<u32>,
    launching: bool,
    launch_until: u64,
    epoch: u64,
    codex: bool,
    retry: u64,
    refresh: Refresh,
    busy: bool,
    queue: VecDeque<(String, String)>,
    error: String,
    blocked: bool,
    saver: bool,
    last_save: u64,
    last_tick: u64,
    route: Option<std::net::IpAddr>,
    route_checked: u64,
    staged: Option<Vec<Feed>>,
    deferred: bool,
    diagnostics: Value,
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
            lane: Default::default(),
            activity: Default::default(),
            cfg: vec![],
            provider: Provider::read(),
            dns: None,
            dns_next: 0,
            read_next: 0,
            backoff: 0,
            last_confirmed: None,
            codex_pids: HashSet::new(),
            launching: false,
            launch_until: 0,
            epoch: 0,
            codex: false,
            retry: 0,
            refresh: Refresh::default(),
            busy: false,
            queue: VecDeque::new(),
            blocked: !error.is_empty(),
            error,
            saver: false,
            last_save: now(),
            last_tick: 0,
            route: None,
            route_checked: 0,
            staged: None,
            deferred: false,
            diagnostics: Value::Null,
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
    fn quality() -> HashMap<String, Quality> {
        std::fs::read(win::root().join("focus-quality.bin"))
            .ok()
            .and_then(|bytes| win::crypt(&bytes, false).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    fn rebuild(&mut self) {
        let stats = Self::quality();
        self.lane = Lane::default();
        self.cfg = sub::merge(&self.db.feeds);
        for (i, n) in self.cfg.iter_mut().enumerate() {
            let key = json!([
                self.provider.target().map(|p| (&p.host, p.port)),
                n["type"],
                n["server"],
                n["port"],
                n["name"]
            ])
            .to_string();
            let quality = stats
                .get(&key)
                .filter(|q| now().saturating_sub(q.updated) < 30 * 86400)
                .cloned()
                .unwrap_or_default();
            self.lane.nodes.push(Node {
                name: n["name"].as_str().unwrap_or("未命名线路").into(),
                key,
                quality,
                ..Default::default()
            });
            n["name"] = json!(format!("N{i}"));
        }
    }
    fn save_quality(&mut self) {
        self.last_save = now();
        let mut stats = Self::quality();
        stats.retain(|_, q| self.last_save.saturating_sub(q.updated) < 30 * 86400);
        stats.extend(
            self.lane
                .nodes
                .iter()
                .filter(|n| n.quality.checks > 0)
                .map(|n| (n.key.clone(), n.quality.clone())),
        );
        if let Err(e) = win::crypt(&serde_json::to_vec(&stats).unwrap(), true)
            .and_then(|b| win::save("focus-quality.bin", &b))
        {
            self.error = e;
        }
    }
    fn publish(&self) {
        let t = now();
        let target = self.provider.target();
        *self.view.lock().unwrap() = json!({"codex":self.codex,"running":self.k.is_some(),"enabled":self.db.enabled,
            "provider":target.map(|p|p.url.trim_end_matches('/').trim_start_matches("https://")),"inferred":target.is_some_and(|p|p.inferred),
            "local":self.provider==Provider::Local,"dns":self.dns,"backoff":t<self.backoff,"unobserved":self.control_misses>0,
            "ready":self.ready(t),"lastConfirmed":self.last_confirmed,"launching":self.launching || (!self.codex && t<self.launch_until),
            "diagnostics":self.diagnostics,"active":self.activity.count,"lastSeen":self.activity.last_seen,
            "core":core::path().is_some(),"busy":self.busy,"deferred":self.deferred,"startup":win::startup(),
            "history":self.db.history.iter().take(24).collect::<Vec<_>>(),"error":self.error,"lane":self.lane.snapshot(t),
            "feeds":self.db.feeds.iter().map(|f|json!({"label":f.label,"count":f.nodes.len(),"updated":f.updated})).collect::<Vec<_>>()});
    }
    fn ready(&self, t: u64) -> bool {
        self.db.enabled
            && self.k.is_some()
            && self.control_misses == 0
            && self.diagnostics["entry"] == true
            && self.dns == Some(true)
            && t >= self.backoff
            && self.lane.live(t)
            && self.lane.entry.valid(t)
    }
    fn invalidate(&mut self) {
        self.epoch += 1;
        self.dns = None;
        self.dns_next = 0;
        self.backoff = 0;
        self.last_confirmed = None;
        self.launching = false;
        self.control_misses = 0;
        self.diagnostics = Value::Null;
    }
    fn stop(&mut self) -> R<()> {
        self.activity = Activity::default();
        self.invalidate();
        if self.k.take().is_some() {
            self.save_quality();
            self.last_tick = 0;
            self.route_checked = 0;
            self.lane.reset(false, 0);
        }
        Ok(())
    }
    fn apply_feeds(&mut self, feeds: Vec<Feed>) -> R<()> {
        let changed = sub::merge(&feeds) != sub::merge(&self.db.feeds);
        if changed {
            self.stop()?;
        }
        let old = std::mem::replace(&mut self.db.feeds, feeds);
        let was_enabled = self.db.enabled;
        if self.db.feeds.is_empty() {
            self.db.enabled = false;
        }
        if let Err(e) = self.db.save() {
            self.db.feeds = old;
            self.db.enabled = was_enabled;
            return Err(e);
        }
        if changed {
            self.rebuild();
            self.save_quality();
            self.retry = 0
        }
        Ok(())
    }
    fn fetch_next(&mut self) {
        if let Some((url, label)) = self.queue.pop_front() {
            self.busy = true;
            let tx = self.tx.clone();
            let replacing = self.db.feeds.iter().any(|f| f.url == url);
            let probe = self.db.enabled && replacing && now() >= self.backoff;
            let provider = self.provider.clone();
            thread::spawn(move || {
                let result = sub::fetch(&url, label).and_then(|f| {
                    let mut nodes = f.nodes.clone();
                    for (i, n) in nodes.iter_mut().enumerate() {
                        n["name"] = json!(format!("N{i}"));
                    }
                    Kernel::validate(
                        core::config(nodes, "codex.exe"),
                        if probe { f.nodes.len() } else { 0 },
                        provider.target(),
                    )?;
                    Ok(f)
                });
                let _ = tx.send(Msg::Feed(result));
            });
        } else {
            self.busy = false
        }
    }
    fn update(&mut self) {
        self.queue.extend(
            self.db
                .feeds
                .iter()
                .map(|f| (f.url.clone(), f.label.clone())),
        );
        self.fetch_next();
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
    fn safe_to_replace(&mut self) -> bool {
        if self.k.is_none() {
            return true;
        }
        let t = now();
        if self.launching
            || t < self.launch_until
            || self.activity.busy(t)
            || self
                .activity
                .sampled
                .is_none_or(|last| t < last || t - last > 3)
        {
            return false;
        }
        // Recheck the actual tunnels before destroying the old kernel. The last
        // periodic sample may predate a new request or a manual removal.
        let count = self
            .k
            .as_ref()
            .and_then(|k| k.api.connections(&Value::Null, None))
            .map(|s| s.busy);
        self.activity.observe(count, t);
        !self.activity.busy(t)
    }
    fn slow_down(&mut self, t: u64) {
        self.backoff = t + 60;
        self.lane.entry = EntryCheck::default();
        self.lane.scan();
        self.log("服务商暂时繁忙或限制了请求，等 1 分钟再测，保留当前线路。");
    }
    fn apply(&mut self, msg: Msg) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        match msg {
            Msg::Action(op, a, b) => {
                if op == "update" && now() < self.backoff {
                    return Err("服务商暂时繁忙，请稍后再更新。".into());
                }
                if (self.busy || self.deferred)
                    && matches!(op.as_str(), "add" | "remove" | "update")
                {
                    return Err("订阅正在更新，请等当前连接结束后再试。".into());
                }
                self.error.clear();
                match op.as_str() {
                    "add" => {
                        if self.db.feeds.len() >= 10 {
                            return Err("最多保存 10 个订阅。".into());
                        }
                        let label = b.trim().chars().take(32).collect::<String>();
                        if label.is_empty() || label.contains("://") || label.contains('?') {
                            return Err("请输入简短的订阅名称。".into());
                        }
                        let url = sub::subscription_url(&a)?.to_string();
                        if self
                            .db
                            .feeds
                            .iter()
                            .any(|f| f.url == url || f.label == label)
                        {
                            return Err("这个名称或链接已经用过了。".into());
                        }
                        self.queue.push_back((url, label));
                        self.fetch_next();
                    }
                    "update" => self.update(),
                    "remove" => {
                        if !self.safe_to_replace() {
                            return Err("还有连接在用，请等空闲后再删除订阅。".into());
                        }
                        let mut feeds = self.db.feeds.clone();
                        let i = a
                            .parse::<usize>()
                            .ok()
                            .filter(|&i| i < feeds.len())
                            .ok_or("找不到这条订阅。")?;
                        feeds.remove(i);
                        self.apply_feeds(feeds)?;
                        self.log("已删除订阅。");
                    }
                    "startup" => win::autostart(a == "true")?,
                    "pause" if self.db.enabled => {
                        self.stop()?;
                        self.db.enabled = false;
                        self.log("专属入口已关闭。通过这里启动的 Codex 可能断线。");
                    }
                    "start" if !self.db.enabled => {
                        if self.cfg.is_empty() {
                            return Err("请先添加订阅。".into());
                        }
                        if core::path().is_none() {
                            return Err("缺少 mihomo.exe，请完整解压便携包。".into());
                        }
                        self.db.enabled = true;
                        if let Err(e) = self.db.save() {
                            self.db.enabled = false;
                            return Err(e);
                        }
                        self.retry = 0;
                        self.log("已开启守护，正在准备 Codex 专属线路。");
                    }
                    "pause" | "start" => (),
                    "launch" => {
                        let t = now();
                        if self.codex || self.launching || t < self.launch_until {
                            return Err("Codex 已打开或正在启动，不会打断当前任务。".into());
                        }
                        let i = self
                            .lane
                            .current
                            .filter(|_| self.ready(t))
                            .ok_or("线路还没准备好，请稍后再试。")?;
                        self.launching = true;
                        let (tx, epoch) = (self.tx.clone(), self.epoch);
                        thread::spawn(move || {
                            let _ = tx.send(Msg::Launch(epoch, i, win::codex_path()));
                        });
                    }
                    "retry" => {
                        self.retry = 0;
                        if self.k.is_some() {
                            self.lane.scan();
                        }
                    }
                    _ => return Err("此操作不可用。".into()),
                }
            }
            Msg::Notice(e) => return Err(e),
            Msg::Launch(epoch, i, path) => {
                if epoch != self.epoch || !self.launching {
                    return Ok(());
                }
                self.launching = false;
                let exe = path?;
                let apps = win::watched_apps();
                self.diagnostics = diagnostics::snapshot(
                    apps.as_ref(),
                    win::PORT,
                    self.k.as_ref().map(Kernel::pid),
                );
                if !self.ready(now())
                    || self.lane.current != Some(i)
                    || self.provider != Provider::read()
                    || self.k.as_ref().and_then(|k| k.api.selected()) != Some(format!("N{i}"))
                {
                    return Err("线路或服务商已变化，请等检查完成后再启动。".into());
                }
                win::launch_codex(exe)?;
                self.launch_until = now() + 15;
                self.activity = Activity::default();
                self.log("已请求启动 Codex，等待它连接模型服务商。");
            }
            Msg::Dns(epoch, ok) => {
                if self.epoch == epoch && self.db.enabled {
                    if !ok && self.dns == Some(true) {
                        self.invalidate();
                        self.lane.reset(self.k.is_some(), now());
                    }
                    self.dns = Some(ok);
                    self.dns_next = now() + if ok { 120 } else { 15 };
                }
            }
            Msg::Entry(epoch, i, ticket, status) => {
                let t = now();
                if epoch != self.epoch
                    || self.lane.current != Some(i)
                    || self.lane.entry.pending != Some(ticket)
                {
                    return Ok(());
                }
                if t < self.backoff {
                    self.lane.entry.pending = None;
                    return Ok(());
                }
                if status.is_some_and(core::backoff) {
                    self.slow_down(t);
                    return Ok(());
                }
                self.lane.entry.finish(ticket, status.is_some(), t);
                if self.lane.entry.failures >= 3 {
                    self.lane.nodes[i].quarantine = t + 90;
                    self.lane.nodes[i].fail = 3;
                    self.log("专属入口连续 3 次没连上，正在找备用线路。");
                } else if self.lane.entry.failures == 1 {
                    self.log("专属入口暂时没连上，正在重试。");
                }
            }
            Msg::Result(epoch, i, result) => {
                if epoch != self.epoch || !self.lane.inflight.contains(&i) {
                    return Ok(());
                }
                let t = now();
                if t < self.backoff || result.is_some_and(core::Probe::backoff) {
                    self.lane.defer_probe(i);
                    if t >= self.backoff {
                        self.slow_down(t)
                    }
                } else if let Some(msg) =
                    self.lane
                        .record(i, result.is_some(), result.map(|p| p.ms), t)
                {
                    self.log(msg);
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
                    if self.k.is_some()
                        && self
                            .staged
                            .as_ref()
                            .is_some_and(|list| sub::merge(list) != sub::merge(&self.db.feeds))
                    {
                        self.deferred = true;
                        self.log("新线路已下载，等空闲后再换。");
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
    fn change_provider(&mut self, provider: Provider, t: u64) {
        if self.provider == provider {
            return;
        }
        let current = self.lane.current;
        if self.k.is_some() {
            self.save_quality()
        }
        self.provider = provider;
        self.invalidate();
        self.rebuild();
        // Keep the running selector and existing tunnels while sampling the new host.
        self.lane.current = current;
        self.lane.reset(self.k.is_some(), t);
        self.refresh = Refresh::default();
    }
    fn tick(&mut self) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        let t = now();
        let apps = win::watched_apps();
        if let Some(map) = &apps {
            self.codex = map
                .values()
                .any(|&name| matches!(name, "codex" | "desktop"));
            let pids: HashSet<_> = map
                .iter()
                .filter_map(|(&pid, &name)| (name == "codex").then_some(pid))
                .collect();
            if pids != self.codex_pids || pids.is_empty() {
                self.last_confirmed = None;
                self.codex_pids = pids;
            }
        } else {
            self.last_confirmed = None;
        }
        if t >= self.read_next {
            self.read_next = t + 5;
            self.change_provider(Provider::read(), t);
        }
        if !self.db.enabled || self.cfg.is_empty() {
            if self.k.is_some() {
                self.stop()?;
            }
            if self.deferred {
                self.finish_batch()?;
            }
            return Ok(());
        }
        if self.k.as_mut().is_some_and(|k| !k.alive()) {
            self.stop()?;
            self.retry = t + 5;
            return Err("线路组件意外关闭，5 秒后再试。".into());
        }
        let resumed = self.last_tick != 0 && t.saturating_sub(self.last_tick) > 25;
        self.last_tick = t;
        if resumed || t.saturating_sub(self.route_checked) >= 10 {
            self.saver = win::saver();
            let route = win::route_hint();
            if resumed || (self.route_checked != 0 && route != self.route) {
                self.invalidate();
                self.lane.reset(self.k.is_some(), t);
                self.activity = Activity::default();
                self.log("电脑刚唤醒或换了网络，正在重新检查线路。");
            }
            self.route_checked = t;
            self.route = route;
        }
        if let Some(target) = self
            .provider
            .target()
            .filter(|_| t >= self.dns_next)
            .cloned()
        {
            self.dns_next = u64::MAX;
            let (tx, epoch) = (self.tx.clone(), self.epoch);
            thread::spawn(move || {
                let _ = tx.send(Msg::Dns(epoch, target.public_dns()));
            });
        }
        if self.k.is_none() {
            if self.deferred {
                self.finish_batch()?;
                return Ok(());
            }
            if t < self.retry || self.dns != Some(true) {
                return Ok(());
            }
            self.retry = t + 30;
            self.k = Some(Kernel::run(core::config(self.cfg.clone(), "codex.exe"))?);
            self.lane.scan();
            self.error.clear();
        }
        if t.saturating_sub(self.last_save) >= 60 {
            self.save_quality();
        }
        let kernel = self.k.as_ref().unwrap();
        let api = kernel.api.clone();
        self.diagnostics = diagnostics::snapshot(apps.as_ref(), win::PORT, Some(kernel.pid()));
        let sample = api.connections(&self.diagnostics["sources"], self.provider.target());
        self.activity.sample(sample.as_ref(), t);
        let previous_route = |current| {
            json!(sample
                .as_ref()
                .is_some_and(|s| s.confirmed.iter().any(|&i| Some(i) != current)))
        };
        self.diagnostics["previousRoute"] = previous_route(self.lane.current);
        self.last_confirmed = self.lane.confirmation(
            self.last_confirmed,
            sample.as_ref(),
            self.diagnostics["entry"] == true && self.diagnostics["viaSwitch"] != true,
            t,
        );
        if sample.is_some() {
            self.control_misses = 0;
        } else {
            self.control_misses = self.control_misses.saturating_add(1);
        }
        if self.control_misses > 0 {
            return Ok(());
        }
        if self.deferred && self.safe_to_replace() {
            self.finish_batch()?;
            return Ok(());
        }
        let Some(target) = self.provider.target().cloned() else {
            return Ok(());
        };
        if self.dns != Some(true) || t < self.backoff || self.diagnostics["entry"] != true {
            return Ok(());
        }
        let busy = self.launching || t < self.launch_until || self.activity.transferring(t);
        if let Some(msg) = self.lane.select(&api, t, busy)? {
            self.last_confirmed = None;
            self.log(msg);
        }
        self.diagnostics["previousRoute"] = previous_route(self.lane.current);
        if self.lane.live(t) && self.lane.entry.valid(t) {
            self.refresh = Refresh::default();
        }
        if self.lane.live(t) && self.lane.entry.pending.is_none() && t >= self.lane.entry.next {
            let i = self.lane.current.unwrap();
            self.ticket += 1;
            let ticket = self.ticket;
            self.lane.entry.pending = Some(ticket);
            let entry_target = target.clone();
            let (tx, api, epoch) = (self.tx.clone(), api.clone(), self.epoch);
            thread::spawn(move || {
                let status = api.check_entry(&format!("N{i}"), &entry_target);
                let _ = tx.send(Msg::Entry(epoch, i, ticket, status));
            });
        }
        if self.lane.current.is_none()
            && self
                .refresh
                .due(&self.lane.nodes, t, self.busy || self.deferred)
        {
            self.refresh.schedule(t, self.route.is_some());
            if self.route.is_some() {
                self.log("所有线路都连续 3 次没连上，正在更新订阅。");
                self.update();
            } else if self
                .db
                .history
                .front()
                .is_none_or(|(_, m)| !m.contains("似乎没联网"))
            {
                self.log("电脑似乎没联网，稍后再更新订阅。");
            }
        }
        let lane = &mut self.lane;
        let limit = if (self.saver || busy) && !lane.warning() {
            3
        } else {
            6
        };
        let mut due = lane.due(t, self.saver);
        for slot in lane.inflight.len()..limit {
            // Reserve one slot for untested nodes, unless the current route needs a check.
            let pending_first = slot + 1 == limit
                && !lane.pending.is_empty()
                && due.front().copied() != lane.current;
            let Some(i) = (if pending_first {
                lane.pending.pop_front()
            } else {
                due.pop_front().or_else(|| lane.pending.pop_front())
            }) else {
                break;
            };
            if !lane.inflight.insert(i) {
                continue;
            }
            lane.pending.retain(|&x| x != i);
            let (api, tx, epoch) = (api.clone(), self.tx.clone(), self.epoch);
            let target = target.clone();
            thread::spawn(move || {
                let result = api.probe(&format!("N{i}"), &target);
                let _ = tx.send(Msg::Result(epoch, i, result));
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
    fn import_feeds_but_never_old_device_consent() {
        let old=br#"{"feeds":[{"url":"https://EXAMPLE.org:443/sub?q=a%2Fb#title","label":"demo","kind":"URI","nodes":[],"skipped":0,"updated":0}],"routing":{"scope":"device"},"paused":false,"take":true,"enabled":true,"history":[[42,"daily"]]}"#;
        let mut db = Store::decode(old, true).unwrap();
        let prior = Store::decode(old, false).unwrap();
        assert!(!prior.enabled && prior.history.is_empty());
        assert_eq!(prior.feeds.len(), 1);
        assert_eq!(db.feeds[0].url, "https://example.org/sub?q=a%2Fb");
        assert!(!db.enabled && db.history.is_empty());
        db.enabled = true;
        let saved = serde_json::to_vec(&db).unwrap();
        assert!(Store::decode(&saved, false).unwrap().enabled);
        assert!(!String::from_utf8(saved).unwrap().contains("routing"));
    }
    #[test]
    fn confirmation_survives_idle_only_on_the_same_route() {
        let lane = Lane {
            current: Some(1),
            ..Default::default()
        };
        let mut traffic = core::Traffic {
            busy: 3,
            confirmed: vec![0],
            ..Default::default()
        };
        assert_eq!(lane.confirmation(None, Some(&traffic), true, 100), None);
        traffic.confirmed.push(1);
        let at = lane.confirmation(None, Some(&traffic), true, 100);
        assert_eq!(at, Some(100));
        assert_eq!(lane.confirmation(at, Some(&traffic), false, 101), None);
        assert_eq!(lane.confirmation(at, None, true, 102), None);
        traffic.confirmed.pop();
        assert_eq!(lane.confirmation(at, Some(&traffic), true, 103), None);
        traffic.confirmed.clear();
        assert_eq!(lane.confirmation(at, Some(&traffic), true, 129), at);
        assert_eq!(lane.confirmation(at, Some(&traffic), true, 130), at);
        assert_eq!(lane.confirmation(at, Some(&traffic), true, 3600), at);
        traffic.confirmed.push(1);
        assert_eq!(
            lane.confirmation(at, Some(&traffic), true, 3601),
            Some(3601)
        );
        traffic.confirmed.clear();
        assert_eq!(lane.confirmation(at, Some(&traffic), true, 90), None);
    }
    #[test]
    fn busy_provider_does_not_penalize_nodes_or_lose_inflight_probes() {
        for status in [429, 500, 503, 599] {
            assert!(core::Probe { status, ms: 45 }.backoff());
            let mut lane = Lane {
                nodes: vec![Node::default(); 3],
                current: Some(1),
                inflight: HashSet::from([0, 1]),
                ..Default::default()
            };
            lane.nodes[1].record(true, Some(91), 100);
            lane.defer_probe(1);
            lane.scan();
            lane.defer_probe(0);
            assert_eq!(lane.pending, VecDeque::from([1, 2, 0]));
            assert!(lane.inflight.is_empty());
            assert_eq!(lane.nodes[1].fail, 0);
            assert_eq!(lane.nodes[1].quality.checks, 1);
            assert!(lane.live(160));
        }
        for status in [200, 301, 401, 403, 404] {
            assert!(!core::backoff(status))
        }
    }
    #[test]
    fn transient_idle_and_unknown_do_not_count_as_safe() {
        let mut a = Activity::default();
        assert!(a.busy(10));
        a.observe(Some(2), 11);
        a.observe(Some(0), 15);
        assert!(a.busy(34));
        assert!(!a.busy(35));
        a.observe(None, 36);
        assert!(a.busy(60));
        a.observe(Some(0), 61);
        a.observe(Some(1), 78);
        assert!(a.busy(100));
        assert_eq!(a.last_seen, Some(78));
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
            .record(0, false, None, 10)
            .unwrap()
            .contains("正在重试"));
        lane.changed_node(Some(1), 12);
        lane.inflight.insert(1);
        assert_eq!(lane.record(1, true, Some(55), 15), None);
        lane.inflight.insert(1);
        lane.record(1, false, None, 20);
        lane.inflight.insert(1);
        assert!(lane
            .record(1, true, Some(72), 28)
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
    fn idle_tunnel_allows_selection_but_not_replacement() {
        let mut a = Activity::default();
        let mut s = core::Traffic {
            busy: 1,
            flows: vec![("id".into(), 1, 2)],
            ..Default::default()
        };
        for t in 1..=21 {
            a.sample(Some(&s), t);
        }
        assert!(!a.transferring(21) && a.busy(21));
        s.flows[0].2 += 1;
        a.sample(Some(&s), 22);
        assert!(a.transferring(22));
        for t in 23..=42 {
            a.sample(Some(&s), t);
        }
        s.flows[0].0 = "next".into();
        a.sample(Some(&s), 43);
        assert!(a.transferring(43));
        s.flows.clear();
        a.sample(Some(&s), 44);
        assert!(a.sampled.is_none());
        let empty = core::Traffic::default();
        for t in 45..=65 {
            a.sample(Some(&empty), t);
        }
        assert!(!a.busy(65));
        a.sample(Some(&empty), 70);
        assert!(a.busy(70) && a.transferring(70));
        a.sample(None, 71);
        assert!(a.busy(71) && a.transferring(71));
    }
    #[test]
    fn first_choice_waits_for_multiple_batches_and_rechecks() {
        let mut lane = Lane {
            nodes: vec![Node::default(); 18],
            ..Default::default()
        };
        lane.scan();
        assert_eq!(
            lane.pending.iter().take(6).copied().collect::<Vec<_>>(),
            [0, 3, 6, 9, 12, 15]
        );
        for n in &mut lane.nodes[..6] {
            n.record(true, Some(200), 100);
        }
        assert_eq!(lane.candidate(100, false), None);
        for n in &mut lane.nodes[6..12] {
            n.record(true, Some(50), 101);
        }
        assert_eq!(lane.candidate(101, false), None);
        for i in lane.due(103, false) {
            lane.nodes[i].record(true, Some(50), 103);
        }
        assert!(lane.candidate(103, false).unwrap() >= 6);
    }
    #[test]
    fn selection_timeout_does_not_block_failover() {
        let mut lane = Lane {
            nodes: vec![Node::default(); 2],
            ..Default::default()
        };
        lane.nodes[0].record(true, Some(60), 100);
        assert_eq!(lane.candidate(100, false), None);
        assert_eq!(lane.candidate(112, false), Some(0));
        lane.changed_node(Some(0), 112);
        for _ in 0..3 {
            lane.nodes[0].record(false, None, 113);
        }
        assert_eq!(lane.candidate(113, true), None);
        lane.changed_node(None, 113);
        lane.nodes[1].record(true, Some(55), 114);
        assert_eq!(lane.candidate(114, true), Some(1));
    }
    #[test]
    fn build_three_backups_during_scan() {
        let mut lane = Lane {
            nodes: vec![Node::default(); 10],
            current: Some(0),
            pending: (4..10).collect(),
            ..Default::default()
        };
        for n in &mut lane.nodes[..4] {
            n.record(true, Some(100), 100);
        }
        for t in [105, 110, 115, 120] {
            for i in lane.due(t, false) {
                lane.nodes[i].record(true, Some(100), t);
            }
        }
        assert_eq!(lane.snapshot(120)["backups"], 3);
    }
    #[test]
    fn slower_top_score_does_not_hide_a_faster_backup() {
        let mut nodes = vec![Node::default(); 3];
        for (index, delay) in [1100, 1200, 150].into_iter().enumerate() {
            for _ in 0..4 {
                nodes[index].record(true, Some(if index == 0 { 1100 } else { 100 }), 210);
            }
            nodes[index].record(true, Some(delay), 215);
            nodes[index].score = [65, 95, 85][index];
        }
        assert_eq!(decide(&nodes, Some(0), 220, 100, false).0, Some(2));
        assert_eq!(decide(&nodes[..2], Some(0), 220, 100, false).0, Some(0));
    }
    #[test]
    fn slow_requires_three_samples_and_a_proven_faster_route() {
        let mut lane = Lane {
            nodes: vec![Node::default(); 2],
            current: Some(0),
            switched: 100,
            ..Default::default()
        };
        for _ in 0..4 {
            lane.nodes[1].record(true, Some(100), 215);
        }
        for d in [1200, 55, 1000, 1100] {
            lane.nodes[0].record(true, Some(d), 215);
        }
        assert!(!lane.nodes[0].slow());
        lane.nodes[0].record(true, Some(1000), 216);
        assert!(lane.nodes[0].slow());
        assert_eq!(lane.candidate(220, false), Some(0));
        lane.nodes[1].record(true, Some(90), 217);
        assert_eq!(lane.candidate(219, false), Some(0));
        assert_eq!(lane.candidate(220, true), Some(0));
        assert!(lane.reason.contains("空闲"));
        assert_eq!(lane.candidate(220, false), Some(1));
        lane.entry.failures = 1;
        assert_eq!(lane.candidate(221, false), Some(0));
    }
    #[test]
    fn legacy_quality_has_no_fabricated_latency() {
        let q: Quality =
            serde_json::from_value(json!({"checks":10,"passes":9,"updated":100})).unwrap();
        assert_eq!((q.score, q.median, q.p95, q.jitter), (0, 0, 0, 0));
    }
    #[test]
    fn cooldown_and_failover() {
        let mut nodes = [Node::default(), Node::default()];
        for _ in 0..5 {
            nodes[0].record(true, Some(1500), 500);
            nodes[1].record(true, Some(50), 500);
        }
        assert_eq!(choose(&nodes, Some(0), 501, 400, false), Some(0));
        assert_eq!(choose(&nodes, Some(0), 501, 100, false), Some(1));
        assert_eq!(choose(&nodes, Some(0), 501, 100, true), Some(0));
        for i in 1..=3 {
            nodes[0].record(false, None, 502);
            assert_eq!(
                choose(&nodes, Some(0), 503, 500, true),
                Some(if i == 3 { 1 } else { 0 })
            );
        }
        assert_eq!(choose(&nodes, Some(0), 1000, 500, false), None);
    }
    #[test]
    fn stable_beats_fast_but_erratic() {
        let mut nodes = [Node::default(), Node::default()];
        for d in [18, 228, 21, 191, 33] {
            nodes[0].record(true, Some(d), 100);
            nodes[1].record(true, Some(125), 100);
        }
        assert_eq!(choose(&nodes, None, 101, 0, false), Some(1));
        assert!(nodes[1].score > nodes[0].score);
    }
    #[test]
    fn stale_checks_cannot_authorize_next_choice() {
        let mut lane = Lane::default();
        lane.nodes.push(Node::default());
        lane.nodes[0].record(true, Some(80), 100);
        lane.current = Some(0);
        lane.entry.pending = Some(42);
        assert!(!lane.entry.finish(41, true, 100));
        assert!(!lane.entry.valid(100));
        assert!(lane.entry.finish(42, true, 101));
        assert!(lane.entry.valid(101));
        assert!(!lane.entry.valid(191));
        lane.entry.pending = Some(43);
        lane.changed_node(None, 102);
        assert!(!lane.entry.finish(43, true, 103));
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
        nodes[0].record(true, Some(20), 99);
        assert_eq!(choose(&nodes, Some(0), 100, 99, true), Some(1));
    }
}

use crate::{
    core::{self, Kernel},
    now,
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
        let bytes = std::fs::read(path).map_err(|_| "无法读取本地订阅")?;
        Self::decode(&win::crypt(&bytes, false)?)
    }
    fn decode(bytes: &[u8]) -> R<Self> {
        let mut db: Self = serde_json::from_slice(bytes).map_err(|_| "本地订阅读取失败")?;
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
    if let Some(i) = pin.filter(|&i| nodes[i].good(t)) {
        return Some(i);
    }
    if let Some(i) = current {
        let cur = &nodes[i];
        if cur.fail < 3 && cur.quarantine <= t {
            if active || pin == Some(i) || cur.fail > 0 || t.saturating_sub(switched) < 300 {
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
    Result(u64, usize, bool, Option<u64>),
    Feed(R<Feed>),
    Exit,
}
pub struct Bridge {
    pub tx: Sender<Msg>,
    pub view: Arc<Mutex<Value>>,
}
struct Guard {
    db: Store,
    k: Option<Kernel>,
    tx: Sender<Msg>,
    view: Arc<Mutex<Value>>,
    nodes: Vec<Node>,
    cfg: Vec<Value>,
    current: Option<usize>,
    pin: Option<usize>,
    switched: u64,
    owned: bool,
    epoch: u64,
    inflight: HashSet<usize>,
    pending: VecDeque<usize>,
    upstream: Option<win::Original>,
    codex: bool,
    until: u64,
    retry: u64,
    refresh: Refresh,
    busy: bool,
    queue: VecDeque<(String, String)>,
    error: String,
    trend: VecDeque<(u64, Option<u64>)>,
    blocked: bool,
    connections: Option<usize>,
    checked: u64,
    saver: bool,
    last_save: u64,
    last_tick: u64,
    route: Option<std::net::IpAddr>,
    route_checked: u64,
    verify: bool,
    outage: Option<u64>,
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
            nodes: vec![],
            cfg: vec![],
            current: None,
            pin: None,
            switched: 0,
            owned: false,
            epoch: 0,
            inflight: HashSet::new(),
            pending: VecDeque::new(),
            upstream: None,
            codex: false,
            until: 0,
            retry: 0,
            refresh: Refresh::default(),
            busy: false,
            queue: VecDeque::new(),
            blocked: !error.is_empty(),
            error,
            trend: VecDeque::new(),
            connections: None,
            checked: 0,
            saver: false,
            last_save: now(),
            last_tick: 0,
            route: None,
            route_checked: 0,
            verify: false,
            outage: None,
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
        self.nodes.clear();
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
            let quality = stats
                .get(&key)
                .filter(|q| now().saturating_sub(q.updated) < 30 * 86400)
                .cloned()
                .unwrap_or_default();
            self.nodes.push(Node {
                name: n["name"].as_str().unwrap_or("节点").into(),
                proto: n["type"].as_str().unwrap_or("").into(),
                source,
                key,
                quality,
                ..Default::default()
            });
            n["name"] = json!(format!("N{i}"));
        }
        self.pin = None;
    }
    fn save_quality(&mut self) {
        self.last_save = now();
        let stats: HashMap<_, _> = self
            .nodes
            .iter()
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
 "saver":self.saver,"verifying":self.verify,"ready": !self.verify && self.current.is_some_and(|i| self.nodes[i].ready(t)),"connections":self.connections,"core":core::path().is_some(),"busy":self.busy,"startup":win::startup(),"nodes":self.nodes,"current":self.current,"pin":self.pin,"history":self.db.history,"error":self.error,"trend":self.trend,"inflight":self.inflight.len(),"pending":self.pending.len(),
 "feeds":self.db.feeds.iter().map(|f|json!({"label":f.label,"kind":f.kind,"count":f.nodes.len(),"skipped":f.skipped,"updated":f.updated})).collect::<Vec<_>>()});
    }
    fn release(&mut self) -> R<()> {
        if self.owned {
            win::restore()?;
            self.owned = false;
            self.connections = None;
            self.log("已释放 Windows 系统代理")
        }
        Ok(())
    }
    fn stop(&mut self) -> R<()> {
        self.release()?;
        if self.k.take().is_some() {
            self.save_quality();
            self.epoch += 1;
            self.verify = false;
            self.outage = None;
            self.last_tick = 0;
            self.inflight.clear();
            self.pending.clear();
            self.current = None;
            self.trend.clear();
            self.connections = None;
            for n in &mut self.nodes {
                n.reset_samples();
            }
            self.log("检测已停止，内核已退出");
        }
        Ok(())
    }
    fn apply_feeds(&mut self, feeds: Vec<Feed>) -> R<()> {
        let changed = sub::merge(&feeds) != sub::merge(&self.db.feeds);
        let old = std::mem::replace(&mut self.db.feeds, feeds);
        if let Err(e) = self.db.save() {
            self.db.feeds = old;
            return Err(e);
        }
        if changed {
            self.stop()?;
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
            thread::spawn(move || {
                let result = sub::fetch(&url, label).and_then(|f| {
                    let mut nodes = f.nodes.clone();
                    for (i, n) in nodes.iter_mut().enumerate() {
                        n["name"] = json!(format!("N{i}"))
                    }
                    Kernel::validate(
                        core::config(nodes, None, "codex.exe"),
                        if replacing { f.nodes.len() } else { 0 },
                    )?;
                    Ok(f)
                });
                let _ = tx.send(Msg::Feed(result));
            });
        } else {
            self.busy = false
        }
    }
    fn update(&mut self, index: Option<usize>) {
        for (i, f) in self.db.feeds.iter().enumerate() {
            if index.is_none_or(|x| x == i) {
                self.queue.push_back((f.url.clone(), f.label.clone()))
            }
        }
        self.fetch_next()
    }
    fn apply(&mut self, msg: Msg) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        match msg {
            Msg::Action(op, a, b) => {
                let i = a.parse::<usize>().ok();
                if self.busy && matches!(op.as_str(), "add" | "remove" | "update") {
                    return Err("订阅正在更新".into());
                }
                self.error.clear();
                match op.as_str() {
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
                            return Err("名称或订阅已存在".into());
                        }
                        self.queue.push_back((url, label));
                        self.fetch_next()
                    }
                    "update" => self.update(i),
                    "remove" => {
                        let mut feeds = self.db.feeds.clone();
                        feeds.remove(i.filter(|&i| i < feeds.len()).ok_or("订阅不存在")?);
                        self.apply_feeds(feeds)?;
                        self.log("已删除订阅");
                    }
                    "startup" => {
                        win::autostart(a == "true")?;
                        self.log("已更新登录启动设置")
                    }
                    "pause" => {
                        self.db.paused = !self.db.paused;
                        if self.db.paused {
                            self.stop()?
                        }
                        self.log(if self.db.paused {
                            "守护已暂停"
                        } else {
                            "已恢复自动守护"
                        })
                    }
                    "take" => {
                        let enable = a == "true";
                        if !enable {
                            self.release()?
                        } else {
                            win::previous()?.upstream()?;
                        }
                        self.db.take = enable;
                        self.retry = 0;
                        self.log(if enable {
                            "已授权接管，等待健康线路"
                        } else {
                            "已切回观察模式"
                        })
                    }
                    "scan" => {
                        if self.k.is_none() {
                            return Err("请先启动 Codex、导入订阅并恢复守护".into());
                        }
                        self.pending = (0..self.nodes.len())
                            .filter(|i| !self.inflight.contains(i))
                            .collect();
                    }
                    "pin" => {
                        if let Some(i) = i {
                            if !self.nodes.get(i).is_some_and(|n| n.good(now())) {
                                return Err("请先确认此节点近期检测成功".into());
                            }
                        }
                        self.pin = i;
                        self.log(if i.is_some() {
                            "已锁定首选节点，失效时允许回退"
                        } else {
                            "已解除锁定"
                        })
                    }
                    "clear" => {
                        self.db.history.clear();
                        self.db.save()?;
                    }
                    _ => return Err("未知操作".into()),
                }
            }
            Msg::Result(epoch, i, reach, ms) => {
                if self.epoch == epoch {
                    self.inflight.remove(&i);
                    let old_ms = self.nodes[i].delay;
                    self.nodes[i].record(reach, ms, now());
                    if self.current == Some(i) {
                        let verify = std::mem::take(&mut self.verify);
                        if ms.is_none() {
                            self.outage.get_or_insert_with(now);
                            if self.nodes[i].fail == 1 {
                                let previous =
                                    old_ms.map_or("未知".into(), |v| format!("{v} ms"));
                                let reason = if reach {
                                    "辅助站可达，目标站未通过"
                                } else {
                                    "目标站和辅助站均未通过"
                                };
                                self.log(format!("#{} 预警：{reason}，上次 {previous}", i + 1));
                            }
                            if verify || self.nodes[i].fail == 3 {
                                self.nodes[i].quarantine = now() + 90;
                                let cause = if verify {
                                    "切换复测未通过"
                                } else {
                                    "连续失败 3 次"
                                };
                                self.log(format!("#{} {cause}，暂时隔离并寻找备用线路", i + 1));
                            }
                        } else if let Some(start) = self.outage.take() {
                            self.log(format!(
                                "#{} 目标站探测恢复，耗时 {} 秒",
                                i + 1,
                                now().saturating_sub(start)
                            ));
                        }
                        self.trend.push_back((now(), ms));
                        if self.trend.len() > 60 {
                            self.trend.pop_front();
                        }
                    }
                }
            }
            Msg::Feed(result) => {
                let r = result.and_then(|feed| {
                    let mut list = self.db.feeds.clone();
                    if let Some(f) = list.iter_mut().find(|f| f.url == feed.url) {
                        *f = feed
                    } else {
                        list.push(feed)
                    }
                    self.apply_feeds(list)?;
                    self.log("订阅已通过内核校验并保存");
                    Ok(())
                });
                self.fetch_next();
                r?;
            }
            Msg::Exit => {}
        }
        Ok(())
    }
    fn tick(&mut self) -> R<()> {
        if self.blocked {
            return Ok(());
        }
        let t = now();
        self.codex = win::codex();
        if self.codex {
            self.until = t + 60
        }
        if self.db.paused || self.nodes.is_empty() || t >= self.until {
            return self.stop();
        }
        if self.owned && !win::Original::read()?.owned() {
            self.db.take = false;
            self.owned = false;
            win::restore()?;
            self.log("其他程序更改了系统代理，已取消接管");
            self.stop()?;
            return Err("系统代理已被其他程序修改，不会争抢设置".into());
        }
        if self.k.as_mut().is_some_and(|k| !k.alive()) {
            self.stop()?;
            self.retry = t + 5;
            return Err("内核异常退出，将自动重试".into());
        }
        if self.k.is_none() {
            if t < self.retry {
                return Ok(());
            }
            self.retry = t + 30;
            let orig = win::Original::read()?;
            let up = orig.upstream().ok().flatten();
            self.k = Some(Kernel::run(core::config(
                self.cfg.clone(),
                up,
                "codex.exe",
            ))?);
            self.upstream = Some(orig);
            self.pending = (0..self.nodes.len()).collect();
            self.error.clear();
            self.log("检测到 Codex，开始分批测速");
        }
        let resumed = self.last_tick != 0 && t.saturating_sub(self.last_tick) > 25;
        self.last_tick = t;
        if resumed || t.saturating_sub(self.route_checked) >= 10 {
            self.saver = win::saver();
            let route = win::route_hint();
            if resumed || (self.route_checked != 0 && route != self.route) {
                // Ignore late replies from the old network, even for the same node id.
                self.epoch += 1;
                self.inflight.clear();
                self.pending = (0..self.nodes.len()).collect();
                self.outage = None;
                for n in &mut self.nodes {
                    n.reset_samples();
                }
                if let Some(i) = self.current {
                    self.pending.retain(|&j| j != i);
                    self.pending.push_front(i);
                }
                self.trend.clear();
                self.switched = t;
                self.log("检测到运行间隔或本地出口地址变化，重新评估线路");
            }
            self.route_checked = t;
            self.route = route;
        }
        if t.saturating_sub(self.last_save) >= 180 {
            self.save_quality();
        }
        if self.owned && t >= self.checked + 5 {
            self.connections = self.k.as_ref().unwrap().api.connections();
            self.checked = t;
            if self.connections.is_none() {
                self.stop()?;
                self.retry = t + 5;
                return Err("无法确认内核状态，已回退原网络".into());
            }
        }
        let active = self.owned && self.connections != Some(0);
        let next = choose(
            &self.nodes,
            self.current,
            self.pin,
            t,
            self.switched,
            active,
        );
        if next != self.current {
            self.trend.clear();
            self.verify = false;
            if let Some(i) = next {
                self.k.as_ref().unwrap().api.select(&format!("N{i}"))?;
                self.switched = t;
                self.verify = true;
                self.log(format!(
                    "已选择线路 #{}，评分 {}",
                    i + 1,
                    self.nodes[i].score
                ));
                self.trend.push_back((t, self.nodes[i].delay));
            } else {
                self.release()?;
                self.log("无健康候选线路，已回退原网络")
            }
            self.current = next;
        }
        if !self.verify && self.current.is_some_and(|i| self.nodes[i].good(t)) {
            self.refresh = Refresh::default();
            if self.db.take && !self.owned {
                let orig = self.upstream.as_ref().unwrap();
                if win::Original::read()? != *orig {
                    self.stop()?;
                    self.retry = 0;
                    return Ok(());
                }
                if let Err(e) = orig.take() {
                    self.db.take = false;
                    self.db.save()?;
                    return Err(e);
                }
                self.owned = true;
                self.log("系统代理已接管，按进程分流");
            }
        }
        if self.current.is_none() && self.refresh.due(&self.nodes, t, self.busy) {
            self.refresh.schedule(t, self.route.is_some());
            if self.route.is_none() {
                if self
                    .db
                    .history
                    .front()
                    .is_none_or(|(_, s)| !s.contains("本地路由"))
                {
                    self.log("未检测到本地路由，暂缓刷新订阅");
                }
            } else {
                self.log("全部节点连续三次失败，重新拉取订阅");
                self.update(None);
            }
        }
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by_key(|&i| {
            std::cmp::Reverse((self.nodes[i].delay.is_some(), self.nodes[i].score))
        });
        let mut due = vec![];
        let warning = self.current.is_some_and(|i| self.nodes[i].fail > 0);
        let mut backup = 0;
        let mut priority = HashSet::new();
        for i in order {
            let n = &self.nodes[i];
            let current = Some(i) == self.current;
            let rank = if Some(i) == self.pin { 0 } else { backup };
            let freq = interval(current, warning, rank, self.saver, n.fail > 0);
            if current || Some(i) == self.pin || (warning && rank < 3) {
                priority.insert(i);
            }
            if !current {
                backup += 1;
            }
            if current && self.verify {
                due.push(i);
                continue;
            }
            if self.current.is_some() && n.quarantine > t {
                continue;
            }
            if n.last > 0
                && t.saturating_sub(n.last)
                    >= if self.current.is_none() {
                        freq.min(30)
                    } else {
                        freq
                    }
            {
                due.push(i)
            }
        }
        due.sort_by_key(|&i| (Some(i) != self.current, self.nodes[i].last));
        // Give previously untested nodes a turn even when existing probes time out.
        if !self.pending.is_empty() {
            due.retain(|i| priority.contains(i))
        }
        while self.inflight.len()
            < if self.saver && !warning && self.current.is_some() {
                3
            } else {
                6
            }
        {
            let Some(i) = due
                .iter()
                .copied()
                .find(|i| !self.inflight.contains(i))
                .or_else(|| self.pending.pop_front())
            else {
                break;
            };
            if !self.inflight.insert(i) {
                continue;
            }
            self.pending.retain(|&x| x != i);
            let api = self.k.as_ref().unwrap().api.clone();
            let tx = self.tx.clone();
            let epoch = self.epoch;
            thread::spawn(move || {
                let (ok, ms) = api.probe(&format!("N{i}"));
                let _ = tx.send(Msg::Result(epoch, i, ok, ms));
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
pub fn launch(app: tauri::AppHandle) -> Bridge {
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
        loop {
            if now() != last {
                last = now();
                if win::root().join("show").exists() {
                    let _ = std::fs::remove_file(win::root().join("show"));
                    crate::show(&app);
                }
                if let Err(e) = g.tick() {
                    g.fail(e)
                }
                g.publish();
            }
            match rx.recv_timeout(Duration::from_millis(300)) {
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

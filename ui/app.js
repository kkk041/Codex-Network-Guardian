const $ = (selector) => document.querySelector(selector);
const invoke = window.__TAURI__.core.invoke;
const esc = (v) =>
  String(v)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
const btn = (cmd, icon, title, text = "", cls = "", attrs = "") =>
  `<button type="button" class="${cls}" data-cmd="${cmd}" aria-label="${esc(title)}" title="${esc(title)}" ${attrs}>${icons[icon] || ""}${esc(text)}</button>`;
const titles = {
  home: "Codex Guardian",
  feeds: "线路管理",
  check: "连接详情",
  proxy: "网络详情",
  events: "优化记录",
};
const delayTip = "当前线路到模型服务商的测试延迟，不包含模型思考时间";
let s,
  page = "home",
  topmost = true,
  dismissed = "",
  error = "",
  submit,
  seq = 0,
  pos = "",
  moved = 0;
function html(selector, body) {
  const el = $(selector);
  if (el._html === body) return;
  const focus =
    el.contains(document.activeElement) && document.activeElement.dataset.cmd;
  el.innerHTML = body;
  el._html = body;
  if (focus)
    el.querySelector(`[data-cmd="${CSS.escape(focus)}"]`)?.focus({
      preventScroll: true,
    });
}
function go(to) {
  page = to;
  $("main").scrollTop = 0;
  render();
}
async function widget(op) {
  try {
    const layout = await invoke("widget", { op });
    topmost = layout.top;
    if (op === "fold") page = "home";
  } catch (e) {
    error = String(e);
  }
  if (s) render();
}
async function send(op, a = "", b = "") {
  error = "";
  dismissed = "";
  try {
    await invoke("action", { op, a: String(a), b });
    setTimeout(poll, 150);
  } catch (e) {
    error = String(e);
    render();
  }
}
function modal(title, fields, fn, label) {
  $("#dialog-title").textContent = title;
  $("#fields").innerHTML = fields;
  $("#confirm").textContent = label;
  submit = fn;
  $("dialog").showModal();
  $("dialog input")?.focus();
}
$("#dialog-title + button").innerHTML = icons.x;
$("form").onsubmit = (e) => {
  e.preventDefault();
  submit?.();
  $("dialog").close();
};
$("dialog").onclose = () => {
  $("#fields").replaceChildren();
  submit = null;
};
async function help(state) {
  const topic = state ? `state-${state}` : $("#url")
    ? "feeds"
    : page !== "home"
      ? (page === "proxy" ? "check" : page)
      : s ? `state-${guardianState(s)}` : "start";
  try {
    await invoke("open_guide", { topic });
  } catch (e) {
    error = String(e);
    render();
  }
}
document.addEventListener("mousedown", (e) => {
  if (
    e.button === 0 &&
    e.target.closest("[data-drag]") &&
    !e.target.closest("button")
  ) {
    e.preventDefault();
    widget("drag");
  }
});
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input,.event")) e.preventDefault();
});
window.addEventListener("resize", () => {
  if (s) render();
});
document.addEventListener("keydown", (e) => {
  if (e.key === "F1") {
    e.preventDefault();
    help();
  }
  if (e.key === "Escape" && !$("dialog").open && s) {
    if (page !== "home") go(page === "proxy" ? "check" : "home");
    else widget(innerHeight < 120 ? "hide" : "fold");
  }
});
document.addEventListener("click", (e) => {
  const cmd = e.target.closest("[data-cmd]")?.dataset.cmd;
  if (!cmd || !s) return;
  const [op, i] = cmd.split(":");
  switch (op) {
    case "top":
    case "fold":
    case "hide":
    case "expand":
      return widget(op);
    case "guide":
      return help(i);
    case "goto":
      return go(i);
    case "dismiss":
      dismissed = s.error;
      error = "";
      return render();
    case "close":
      return $("dialog").close();
    case "add":
      return modal(
        "添加订阅",
        `<input id="url" type="password" autocomplete="off" aria-label="订阅链接" placeholder="粘贴 HTTPS 订阅链接" maxlength="8192" required spellcheck="false"><input id="label" aria-label="订阅名称" placeholder="名称（可选）" maxlength="32" autocomplete="off">`,
        () => {
          let n = 1;
          while (s.feeds.some((f) => f.label === `订阅 ${n}`)) n++;
          send(
            op,
            $("#url").value.trim(),
            $("#label").value.trim() || `订阅 ${n}`,
          );
        },
        "添加",
      );
    case "remove":
      return modal(
        "删除订阅？",
        `<p>将从本机移除「${esc(s.feeds[i].label)}」及其线路。${s.feeds.length === 1 ? "网络优化也会停止。" : ""}</p>`,
        () => send(op, i),
        "删除",
      );
    case "start":
      return modal(
        "开启网络优化？",
        "<p>只为从浮窗启动的 Codex 提供专属代理，不改 Windows 系统代理。</p><p>已打开的 Codex 不受影响。请等任务结束后，再从浮窗启动 Codex。</p>",
        () => send(op),
        "确认开启",
      );
    case "pause":
      return modal(
        "停止优化？",
        "<p>停止后会关闭专属代理。正在使用它的 Codex 可能断线，不会自动换回原网络。</p>",
        () => send(op),
        "确认停止",
      );
    case "launch":
      return send(op);
    case "startup":
      return send(op, !s.startup);
    case "retry":
    case "update":
      return send(op);
  }
});
function hint(id) {
  const d = s.diagnostics;
  switch (id) {
    case "missing": return "请完整解压，保留 mihomo.exe";
    case "empty": return "支持 Clash、Surge 和通用订阅";
    case "adding": return "正在检查订阅里的线路";
    case "off": return `已保存 ${s.lane.total} 条线路`;
    case "local": return "还看不到转发后走的线路";
    case "provider": return "请检查 Codex 选用的服务商";
    case "dns": return "已暂停测速，请检查网络和域名";
    case "busy": return "保留当前线路，等一分钟再测";
    case "checking": return s.unobserved ? "暂时读不到连接信息" : "正在检查本机入口";
    case "failed": return "请检查网络，或到「线路管理」更新";
    case "retry": return "刚才没测通，正在重新检查";
    case "old": return "等下次连接时再用新线路";
    case "preparing": return `已检查 ${s.lane.tested} / ${s.lane.total} 条线路`;
    case "opening": return "请稍等，不用重复点";
    case "waiting": return "线路准备好了，随时可以启动";
    case "first":
      if (d.sources?.length) return "已连到入口，还没看到服务商连接";
      if (d.proxy?.codex?.length) return "连到了系统代理，专属线路还没确认";
      return "还没看到连接，可以发条消息试试";
    case "slow": return "连续 3 次偏慢，正在比较备用线路";
    case "active": return d.previousRoute ? "新旧线路上都有连接" : `最近确认 ${clock(s.lastConfirmed)} · 当前线路`;
    case "idle": {
      const last = new Date(s.lastConfirmed * 1000);
      const day = last.toDateString() === new Date().toDateString() ? "" : `${last.getMonth() + 1}月${last.getDate()}日 `;
      return `上次确认连接 ${day}${clock(s.lastConfirmed)}`;
    }
  }
}
function home(id) {
  const { label, tone } = guardianStates[id];
  const state = `<button class="status ${tone}" data-cmd="guide:${id}" title="查看这个状态的说明">${label}</button>`;
  const icon = { missing: "circle-alert", empty: "link-2", adding: "link-2", off: "shield-off" }[id];
  if (icon) return `<div class="empty">${icons[icon]}<h2>${state}</h2><small>${esc(hint(id))}</small></div>`;
  const l = s.lane;
  const detail = id === "active" && !s.diagnostics.previousRoute && l.node
    ? `${l.node} · ${s.provider}` : hint(id);
  return `<div class="home"><div class="state">${state}<small title="${delayTip}">网络延迟</small></div>
    <div class="measure" title="${delayTip}"><div class="number">${l.delay ?? "--"}<small>毫秒</small></div><canvas aria-label="${delayTip}" role="img"></canvas></div>
    <button data-cmd="goto:check" class="route" title="${esc(detail)} · 连接详情" aria-label="连接详情">${icons.radio}<span class="cut">${esc(detail)}</span>${icons["chevron-right"]}</button></div>`;
}
function row(title, small, tool = "") {
  return `<div class="row"><div class="grow"><div class="cut" title="${esc(title)}">${esc(title)}</div>${small ? `<small class="cut" title="${esc(small)}">${esc(small)}</small>` : ""}</div>${tool}</div>`;
}
function feeds() {
  const lock = s.busy || s.deferred ? "disabled" : "";
  return (
    `<div class="tools">${btn("add", "plus", "添加订阅", "添加订阅", "link", lock)}${btn("update", "refresh-cw", "更新订阅", s.busy ? "更新中" : "更新", "", s.feeds.length ? lock : "disabled")}</div>` +
    (s.deferred ? "<small>新线路已下载，等空闲后再换。</small>" : "") +
    s.feeds
      .map((f, i) =>
        row(
          f.label,
          `${f.count} 条线路`,
          btn("remove:" + i, "trash-2", "删除订阅", "", "", lock),
        ),
      )
      .join("") +
    row(
      "登录 Windows 时启动",
      "",
      btn(
        "startup",
        null,
        "登录 Windows 时启动",
        "",
        "switch",
        `role="switch" aria-checked="${s.startup}"`,
      ),
    )
  );
}
function check(id) {
  const { label } = guardianStates[id];
  const l = s.lane;
  const provider = s.provider || (s.local ? "本机或内网" : "未知服务商");
  const q = l.quality;
  const reason = s.backoff || s.unobserved || s.dns === false || !s.running
    ? "先不换线路" : l.reason || "正在检查线路";
  return (
    row(label, hint(id), btn(`guide:${id}`, "circle-question-mark", "查看这个状态的说明")) +
    row(l.node ? `新连接 · ${l.node}` : "自动选线", `${provider}${s.inferred ? " · 根据默认配置推测" : ""}`) +
    row(
      `可靠备用 ${l.backups ?? 0} 条${q ? ` · ${q.score} 分 · 波动 ${q.jitter} ms` : ` · 测通 ${l.available}/${l.total}`}`,
      reason,
      btn("retry", "refresh-cw", "重新检查", "", "", s.running && !s.backoff && s.dns && s.provider ? "" : "disabled"),
    ) +
    `<button class="route proxy-link" data-cmd="goto:proxy" aria-label="${titles.proxy}" title="${titles.proxy}">${icons.radio}<span class="cut">${esc(proxySummary())}</span>${icons["chevron-right"]}</button>`
  );
}
function proxySummary() {
  const p = s.diagnostics?.proxy;
  if (!p) return "系统代理 · 暂时无法读取";
  if (p.guardian) return "系统代理指向专属入口";
  if (p.codex?.length) return `Codex 连到了系统代理 · ${p.codex.join(" / ")}`;
  if (p.core?.length) return `线路组件连到了系统代理 · ${p.core.join(" / ")}`;
  if (p.configured?.length) return `系统代理已设置 · ${p.configured.join(" / ")}`;
  if (p.pac || p.unresolved) return "系统代理 · 实际出口待确认";
  return "系统代理 · 未发现手动设置";
}
function proxy() {
  const d = s.diagnostics || {}, p = d.proxy;
  const ports = (list, none = "暂未观察到") => list?.length ? list.join(" · ") : none;
  const detail = (title, text) => `<div class="row"><div class="grow">${esc(title)}<small>${esc(text)}</small></div></div>`;
  return detail("Codex 连接的已知本机端口", ports(d.ports)) +
    (p ? detail("Windows 手动代理端口", ports(p.configured, p.unresolved ? "无法解析" : "未发现手动设置")) +
      detail("本机已打开的代理端口", ports(p.listening)) +
      detail("Codex 连到的外部代理端口", ports(p.codex)) +
      detail("线路组件连到的外部代理端口", ports(p.core)) +
      (p.guardian ? detail("系统代理指向专属入口", "请检查 Windows 代理设置") : "") +
      (p.pac ? detail("检测到自动代理脚本", "脚本选择的出口无法确认") : "") +
      (p.unresolved ? detail("部分地址无法核对", "域名或未知格式未参与匹配") : "")
      : detail("系统代理", "暂时无法读取设置")) +
    (d.otherLocal?.length ? detail("其他本机连接 · 用途未知", ports(d.otherLocal)) : "") +
    (d.ipv6 === false ? detail("IPv6 连接", "暂时无法读取") : "") +
    detail("只能确认观察到的连接", "无法据此排除虚拟网卡（TUN）或透明代理。") +
    detail(`最近测通 ${s.lane.available} / ${s.lane.total} 条`, s.lane.verified ? "专属入口已测通" : "专属入口尚未确认");
}
function clock(t) {
  return new Date(t * 1000).toLocaleTimeString("zh-CN", { hour12: false });
}
const legacyEvents = new Map([
  ["已开启守护，正在准备 Codex 专属线路。", "已开启优化，正在为 Codex 选择线路。"],
  ["专属入口已关闭。通过这里启动的 Codex 可能断线。", "已停止优化。使用专属代理的 Codex 可能断线。"],
]);
function events() {
  return (
    s.history
      .map(
        ([t, msg]) =>
          `<div class="event"><time>${clock(t)}</time><span>${esc(legacyEvents.get(msg) ?? msg)}</span></div>`,
      )
      .join("") || `<div class="empty">${icons.history}<h2>还没有记录</h2></div>`
  );
}
function draw() {
  const el = $("canvas");
  if (!el) return;
  const a = s.lane.trend.slice(-32).map((x) => x[1]);
  const w = el.clientWidth,
    h = el.clientHeight,
    scale = devicePixelRatio;
  if (!w || !h) return;
  el.width = w * scale;
  el.height = h * scale;
  const c = el.getContext("2d");
  c.scale(scale, scale);
  c.lineCap = "round";
  c.lineJoin = "round";
  c.strokeStyle = "#ffffff15";
  c.setLineDash([2, 4]);
  for (const y of [h * 0.2, h * 0.5, h * 0.8]) {
    c.beginPath();
    c.moveTo(2, y);
    c.lineTo(w - 3, y);
    c.stroke();
  }
  c.setLineDash([]);
  if (!a.length) return;
  const valid = a.filter(Number.isFinite),
    low = Math.min(...valid),
    high = Math.max(...valid);
  const range = Math.max(60, high - low),
    mid = (high + low) / 2;
  const x = (i) =>
    w - 5 - ((a.length - 1 - i) * (w - 9)) / Math.max(7, a.length - 1);
  const y = (v) => h / 2 + ((v - mid) * (h - 14)) / range;
  c.strokeStyle = "#86ebc4";
  c.lineWidth = 1.8;
  c.beginPath();
  let gap = true;
  a.forEach((v, i) => {
    if (v === null) {
      gap = true;
      return;
    }
    if (gap) c.moveTo(x(i), y(v));
    else c.lineTo(x(i), y(v));
    gap = false;
  });
  c.stroke();
  a.forEach((v, i) => {
    if (
      v !== null &&
      i !== a.length - 1 &&
      (a[i - 1] != null || a[i + 1] != null)
    )
      return;
    c.fillStyle = v === null ? "#ffcd86" : "#86ebc4";
    c.beginPath();
    c.arc(
      x(i),
      v === null ? h - 5 : y(v),
      i === a.length - 1 ? 3 : 2,
      0,
      Math.PI * 2,
    );
    c.fill();
  });
}
function render() {
  const id = guardianState(s);
  const alert = error || (s.error !== dismissed ? s.error : "");
  if (innerHeight < 120) {
    const { label, tone } = guardianStates[alert ? "alert" : id];
    html(
      "#pill",
      `${icons.activity}<div class="grow status ${tone}">${label}</div><strong title="${delayTip}">${s.lane.delay ?? "--"}<span class="unit">ms</span></strong>${btn("expand", "chevron-down", "展开浮窗")}`,
    );
    return;
  }
  html(
    "#brand",
    `${page === "home" ? icons.activity : btn(page === "proxy" ? "goto:check" : "goto:home", "arrow-left", "返回")}<h1>${titles[page]}</h1>`,
  );
  html(
    "#windowTools",
    btn("guide", "circle-question-mark", "使用说明") +
      btn(
        "top",
        "pin",
        topmost ? "取消置顶" : "置顶",
        "",
        "",
        `aria-pressed="${topmost}"`,
      ) +
      btn("fold", "minimize-2", "收起浮窗") +
      btn("hide", "minus", "隐藏到托盘"),
  );
  $("#warning").hidden = !alert;
  html(
    "#warning",
    alert ? `<span>${esc(alert)}</span>${btn("dismiss", "x", "关闭提示")}` : "",
  );
  html(
    "main",
    page === "home" ? home(id) : { check, proxy, events, feeds }[page](id),
  );
  const show = page === "home";
  $("footer").hidden = !show;
  const launch = s.ready && !s.codex && !s.launching;
  const action = s.enabled
    ? launch
      ? btn("launch", "play", "启动 Codex", "启动 Codex", "primary")
      : btn("pause", "square", "停止优化", "停止优化", "subtle")
    : !s.feeds.length
      ? btn(
          "add",
          "plus",
          "添加订阅",
          "添加订阅",
          "primary",
          s.busy ? "disabled" : "",
        )
      : btn(
          "start",
          "play",
          "开启优化",
          "开启优化",
          "primary",
          s.core ? "" : "disabled",
        );
  html(
    "footer",
    show
      ? `<div class="group">${btn("goto:feeds", "link-2", titles.feeds)}${btn("goto:events", "history", titles.events)}${launch ? btn("pause", "square", "停止优化") : ""}</div>${action}`
      : "",
  );
  draw();
}
async function poll() {
  const id = ++seq;
  try {
    const data = await invoke("status");
    if (!data || id !== seq) return;
    if (!data.error) dismissed = "";
    s = data;
    render();
    const xy = [screenX, screenY].join(",");
    if (xy !== pos) {
      if (pos) moved = Date.now();
      pos = xy;
    } else if (moved && Date.now() - moved > 650) {
      moved = 0;
      widget("settle");
    }
  } catch (e) {
    error = "暂时无法读取网络状态";
    if (s) render();
    console.error(e);
  }
}
widget("state");
poll();
setInterval(poll, 1000);

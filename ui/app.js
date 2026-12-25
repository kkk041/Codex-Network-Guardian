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
  feeds: "订阅",
  check: "连接详情",
  proxy: "代理详情",
  events: "最近记录",
};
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
async function help() {
  const topic = $("#url")
    ? "feeds"
    : page !== "home"
      ? (page === "proxy" ? "check" : page)
      : s?.error
        ? "trouble"
        : s?.enabled
          ? "metrics"
          : "start";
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
      return help();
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
        `<p>将从本机移除「${esc(s.feeds[i].label)}」及其线路。${s.feeds.length === 1 ? "守护也会停止。" : ""}</p>`,
        () => send(op, i),
        "删除",
      );
    case "start":
      return modal(
        "开启 Codex 守护？",
        "<p>不改 Windows 系统代理。开启后会持续测试服务商的网络延迟。</p><p>已打开的 Codex 不会被接管。请等任务结束后从浮窗启动 Codex。</p>",
        () => send(op),
        "确认开启",
      );
    case "pause":
      return modal(
        "暂停守护？",
        "<p>专属入口会关闭，正在使用它的 Codex 可能断线，不会自动换回原网络。</p>",
        () => send(op),
        "确认暂停",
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
function status() {
  const l = s.lane;
  if (!s.core) return ["缺少组件", "warn"];
  if (!s.feeds.length) return [s.busy ? "正在添加" : "未添加订阅", "quiet"];
  if (!s.enabled) return ["守护未开启", "quiet"];
  if (s.local || s.diagnostics?.viaSwitch) return ["检测到本机转发", "warn"];
  if (!s.provider) return ["无法确认服务商", "warn"];
  if (s.dns === false) return ["地址暂不可用", "warn"];
  if (s.backoff) return ["服务商暂时繁忙", "warn"];
  if (s.unobserved || (s.running && !s.diagnostics?.entry))
    return ["正在重新检查", "warn"];
  if (l.retrying) return ["正在重试", "warn"];
  if (s.codex && s.diagnostics?.previousRoute && !s.confirmed)
    return ["旧连接仍在使用", "quiet"];
  if (!s.ready || !l.verified)
    return l.total && l.tested === l.total && !l.available
      ? ["暂无可用线路", "warn"]
      : ["正在准备线路", "quiet"];
  if (s.launching) return ["正在启动 Codex", "quiet"];
  if (!s.codex) return ["线路已就绪", "quiet"];
  const age = Date.now() / 1000 - s.confirmed;
  if (s.confirmed && age >= 0 && age < 30)
    return ["已确认服务商连接", "good"];
  return ["等待 Codex 连接", "quiet"];
}
function hint(tone) {
  if (s.local || s.diagnostics?.viaSwitch) return "无法确认本机转发后的出口";
  if (!s.provider) return "请检查 Codex 的服务商配置";
  if (s.dns === false) return "无法确认公网地址，已暂停测速";
  if (s.backoff) return "保留当前线路，稍后再测";
  if (s.unobserved) return "暂时读不到连接状态";
  if (s.running && !s.diagnostics?.entry) return "正在核对专属入口";
  if (s.diagnostics?.previousRoute)
    return tone === "good" ? "新旧线路上都有连接" : "新线路尚未确认，旧连接没有切换";
  if (s.lane.slow) return "连续 3 次偏慢，正在检查备用线路";
  if (tone === "good") return `最近确认 ${clock(s.confirmed)} · 当前线路`;
  if (!s.ready) return `已检查 ${s.lane.tested} / ${s.lane.total} 条线路`;
  if (s.launching) return "等待 Codex 打开";
  if (!s.codex) return "专属入口已测通";
  if (s.diagnostics?.sources?.length) return "已连到入口，尚未确认服务商连接";
  if (s.diagnostics?.proxy?.codex?.length) return "已连到系统代理，尚未确认专属线路";
  return "未确认接入，任务结束后从浮窗启动";
}
function home(label, tone) {
  const l = s.lane;
  if (!s.core)
    return empty("circle-alert", "缺少 mihomo.exe", "请完整解压便携包");
  if (!s.feeds.length)
    return empty(
      "link-2",
      s.busy ? "正在检查订阅" : "还没有线路",
      s.busy ? "正在读取供应商的节点" : "Clash · Surge · 通用订阅",
    );
  if (!s.enabled)
    return empty("shield-off", "守护未开启", `已保存 ${l.total} 条线路`);
  const detail = s.ready && !l.slow && !s.diagnostics?.previousRoute && (tone === "good" || !s.codex) && l.node
    ? `${l.node} · ${s.provider}` : hint(tone);
  return `<div class="home"><div class="state"><span class="status ${tone}">${label}</span><small>服务商网络延迟</small></div>
    <div class="measure"><div class="number">${l.delay ?? "--"}<small>毫秒</small></div><canvas aria-label="最近测试延迟" role="img"></canvas></div>
    <button data-cmd="goto:check" class="route" title="${esc(detail)} · 连接详情" aria-label="连接详情">${icons.radio}<span class="cut">${esc(detail)}</span>${icons["chevron-right"]}</button></div>`;
}
function empty(icon, label, hint) {
  return `<div class="empty">${icons[icon]}<h2>${esc(label)}</h2><small>${esc(hint)}</small></div>`;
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
function check() {
  const [label, tone] = status();
  const l = s.lane;
  const provider = s.provider || (s.local ? "本机或内网" : "未知服务商");
  const q = l.quality;
  const reason = s.backoff || s.unobserved || s.dns === false || !s.running
    ? "暂缓选线" : l.reason || "正在检查线路";
  return (
    row(label, hint(tone)) +
    row(l.node ? `新连接 · ${l.node}` : "自动选线", `${provider}${s.inferred ? " · 根据默认配置推测" : ""}`) +
    row(
      `可靠备用 ${l.backups ?? 0} 条${q ? ` · ${q.score} 分 · 波动 ${q.jitter} ms` : ` · 测通 ${l.available}/${l.total}`}`,
      reason,
      btn("retry", "refresh-cw", "重新检查", "", "", s.running && !s.backoff && s.dns && s.provider ? "" : "disabled"),
    ) +
    `<button class="route proxy-link" data-cmd="goto:proxy" aria-label="代理详情" title="代理详情">${icons.radio}<span class="cut">${esc(proxySummary())}</span>${icons["chevron-right"]}</button>`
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
function events() {
  return (
    s.history
      .map(
        ([t, msg]) =>
          `<div class="event"><time>${clock(t)}</time><span>${esc(msg)}</span></div>`,
      )
      .join("") || empty("history", "暂无记录", "")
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
  const [label, tone] = status(),
    alert = error || (s.error !== dismissed ? s.error : "");
  if (innerHeight < 120) {
    const color = alert ? "warn" : tone;
    html(
      "#pill",
      `${icons.activity}<div class="grow status ${color}">${alert ? "请查看提示" : label}</div><strong title="测试延迟">${s.lane.delay ?? "--"}<span class="unit">ms</span></strong>${btn("expand", "chevron-down", "展开浮窗")}`,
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
    page === "home" ? home(label, tone) : { check, proxy, events, feeds }[page](),
  );
  const show = page === "home";
  $("footer").hidden = !show;
  const launch = s.ready && !s.codex && !s.launching;
  const action = s.enabled
    ? launch
      ? btn("launch", "play", "启动 Codex", "启动 Codex", "primary")
      : btn("pause", "pause", "暂停守护", "暂停守护", "subtle")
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
          "开启守护",
          "开启守护",
          "primary",
          s.core ? "" : "disabled",
        );
  html(
    "footer",
    show
      ? `<div class="group">${btn("goto:feeds", "link-2", "订阅")}${btn("goto:events", "history", "最近记录")}${launch ? btn("pause", "pause", "暂停守护") : ""}</div>${action}`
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
    error = "暂时无法读取守护状态";
    if (s) render();
    console.error(e);
  }
}
widget("state");
poll();
setInterval(poll, 1000);

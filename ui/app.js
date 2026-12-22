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
      ? page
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
    if (page !== "home") go("home");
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
        "<p>线路验证通过后，Windows 系统代理会临时指向 127.0.0.1:17897。</p><p>只为识别到的 Codex 连接选线。其他应用沿用原网络，请保持原代理运行。</p>",
        () => send(op),
        "确认开启",
      );
    case "pause":
      if (s.owned)
        return modal(
          "暂停守护？",
          "<p>将换回原来的网络。正在进行的对话或下载可能中断。</p>",
          () => send(op),
          "确认暂停",
        );
      return send(op);
    case "startup":
      return send(op, !s.startup);
    case "retry":
    case "update":
      return send(op);
  }
});
function status() {
  const l = s.lane,
    d = s.diagnostics || {};
  if (!s.core) return ["缺少组件", "warn"];
  if (!s.feeds.length) return [s.busy ? "正在添加" : "未添加订阅", "quiet"];
  if (!s.enabled) return ["守护未开启", "quiet"];
  if (!s.codex) return [s.running ? "即将待机" : "等待 Codex", "quiet"];
  if (s.owned && d.oldListening === false) return ["原代理已关闭", "warn"];
  if (l.retrying) return ["正在重试", "warn"];
  if (!l.verified || !s.owned)
    return [
      l.tested === l.total && !l.available ? "暂无可用线路" : "正在检查线路",
      "quiet",
    ];
  if (!d.entry || s.active === null) return ["正在确认连接", "quiet"];
  if (d.viaSwitch) return ["检测到转发", "warn"];
  if (s.active > 0)
    return [
      d.ports?.some((p) => p !== 17897) ? "部分已接入" : "Codex 已接入",
      d.ports?.some((p) => p !== 17897) ? "warn" : "good",
    ];
  if (d.ports?.some((p) => p !== 17897)) return ["仍有旧连接", "warn"];
  return ["线路已就绪", "quiet"];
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
  if (!s.codex)
    return empty(
      "activity",
      label,
      s.running ? "暂时保留原有连接" : "打开 Codex 后自动检查线路",
    );
  const node = l.node || `已检查 ${l.tested} / ${l.total} 条线路`;
  const detail =
    s.diagnostics?.oldListening === false
      ? "原代理不可用，其他应用可能断网"
      : s.diagnostics?.viaSwitch
        ? "CC Switch 的出口未确认"
        : node;
  return `<div class="home"><div class="state"><span class="status ${tone}">${label}</span><small>测试延迟</small></div>
    <div class="measure"><div class="number">${l.delay ?? "--"}<small>毫秒</small></div><canvas aria-label="最近测试延迟" role="img"></canvas></div>
    <button data-cmd="goto:check" class="route" title="${esc(detail)} · 连接详情" aria-label="连接详情">${icons.radio}<span class="cut">${esc(detail)}</span>${icons["chevron-right"]}</button></div>`;
}
function empty(icon, label, hint) {
  return `<div class="empty">${icons[icon]}<h2>${esc(label)}</h2><small>${esc(hint)}</small></div>`;
}
function row(title, small, tool = "") {
  return `<div class="row"><div class="grow"><div class="cut" title="${esc(title)}">${esc(title)}</div>${small ? `<small>${esc(small)}</small>` : ""}</div>${tool}</div>`;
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
  const d = s.diagnostics || {},
    l = s.lane;
  const seen = s.lastSeen
    ? `上次看到连接 ${clock(s.lastSeen)}`
    : "暂时没看到 Codex 使用这条线路";
  const hint = d.viaSwitch
    ? "Codex 连到了 CC Switch，无法确认它的出口"
    : s.owned && s.active > 0
      ? `有 ${s.active} 条 Codex 连接正通过 Guardian`
      : s.owned
        ? seen
        : "当前没有使用 Guardian 入口";
  return (
    row(status()[0], hint) +
    row(
      l.node || "自动选线",
      `最近测通 ${l.available} / ${l.total} 条 · ${l.verified ? "入口已测通" : "入口尚未确认"}`,
      btn(
        "retry",
        "refresh-cw",
        "重新检查",
        "",
        "",
        s.running ? "" : "disabled",
      ),
    ) +
    row(
      "Codex 本机连接 · " +
        (d.ports?.length ? d.ports.join(" · ") : "暂未观察到"),
      "",
    ) +
    (d.old
      ? row(
          "原代理 · " + d.old,
          d.oldListening === false
            ? "原代理已关闭，请检查其他应用"
            : "其他应用仍需使用原代理",
        )
      : "")
  );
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
    `${page === "home" ? icons.activity : btn("goto:home", "arrow-left", "返回")}<h1>${titles[page]}</h1>`,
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
    page === "home" ? home(label, tone) : { check, events, feeds }[page](),
  );
  const show = page === "home";
  $("footer").hidden = !show;
  const action = s.enabled
    ? btn("pause", "pause", "暂停守护", "暂停守护", "subtle")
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
      ? `<div class="group">${btn("goto:feeds", "link-2", "订阅")}${btn("goto:events", "history", "最近记录")}</div>${action}`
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

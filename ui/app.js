const $ = (selector) => document.querySelector(selector);
const invoke = window.__TAURI__.core.invoke;
const esc = (value) =>
  String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
const time = (t) =>
  new Date(t * 1000).toLocaleString("zh-CN", { hour12: false });
const names = {
  home: "Codex Guardian",
  nodes: "节点",
  feeds: "订阅",
  events: "守护记录",
  settings: "设置",
};
const mark = `<span class="mark">${icons.activity}</span>`;
const btn = (
  op,
  icon,
  label,
  text = "",
  disabled = false,
  cls = "",
  attrs = "",
) =>
  `<button type="button" class="${cls}" title="${esc(label)}" aria-label="${esc(label)}" data-cmd="${op}" ${disabled ? "disabled" : ""} ${attrs}>${icons[icon] || ""}${text}</button>`;
const toggle = (key, label, checked) =>
  btn(
    key,
    null,
    label,
    "",
    false,
    "switch",
    `role="switch" aria-checked="${checked}"`,
  );
const empty = (icon, title, detail = "", control = "") =>
  `<div class="empty">${icons[icon]}<h2>${title}</h2><small>${detail}</small>${control}</div>`;
const line = (title, desc, control) =>
  `<div class="line"><div class="grow"><h3>${title}</h3><small>${desc}</small></div>${control}</div>`;
let page = "home",
  s,
  topmost = true,
  query = "",
  sort = "score",
  submit,
  localError = "",
  dismissed = "",
  lastPoll = 0;
let prevPosition = "",
  positionChanged = 0;
function html(selector, value) {
  const el = $(selector);
  if (el._lastHTML !== value) {
    const focused = el.contains(document.activeElement)
      ? document.activeElement.dataset.cmd
      : null;
    el.innerHTML = value;
    el._lastHTML = value;
    if (focused)
      el.querySelector(`[data-cmd="${CSS.escape(focused)}"]`)?.focus({
        preventScroll: true,
      });
    return true;
  }
  return false;
}
async function widget(op) {
  try {
    const layout = await invoke("widget", { op });
    topmost = layout.top;
    if (op === "fold") page = "home";
    if (s) render();
  } catch (err) {
    localError = String(err);
    if (s) render();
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
window.addEventListener("resize", () => {
  if (s) render();
});
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input")) e.preventDefault();
});
function go(to) {
  page = to;
  $("main").scrollTop = 0;
  render();
}
function modal(title, fields, fn, confirm) {
  $("dialog h2").textContent = title;
  $("#fields").innerHTML = fields;
  $("#confirm").textContent = confirm;
  submit = fn;
  $("dialog").showModal();
  $("dialog input")?.focus();
}
$("dialog .row button").innerHTML = icons.x;
$("form").onsubmit = (e) => {
  e.preventDefault();
  submit?.();
  $("dialog").close();
};
$("dialog").onclose = () => {
  $("#fields").replaceChildren();
  submit = null;
};
async function send(op, a = "", b = "") {
  try {
    localError = "";
    dismissed = "";
    await invoke("action", { op, a: String(a), b });
    setTimeout(poll, 150);
  } catch (err) {
    localError = String(err);
    render();
  }
}
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape" || $("dialog").open) return;
  if (page !== "home") go("home");
  else widget(innerHeight < 120 ? "hide" : "fold");
});
document.addEventListener("click", (e) => {
  const cmd = e.target.closest("[data-cmd]")?.dataset.cmd;
  if (!cmd || !s) return;
  const [op, i] = cmd.split(":");
  switch (op) {
    case "fold":
    case "expand":
    case "top":
    case "hide":
      widget(op);
      break;
    case "goto":
      go(page === i ? "home" : i);
      break;
    case "close":
      $("dialog").close();
      break;
    case "dismiss":
      dismissed = s.error;
      localError = "";
      render();
      break;
    case "add":
      modal(
        "导入订阅",
        `<label for="label">名称</label><input id="label" maxlength="32" autocomplete="off" required placeholder="例如：常用线路">
        <label for="url">HTTPS 订阅链接</label><input type="password" id="url" required spellcheck="false" placeholder="https://" autocomplete="off">
        <small>链接仅在本机解析，使用 Windows 账户加密保存。</small>`,
        () => send("add", $("#url").value.trim(), $("#label").value.trim()),
        "验证并导入",
      );
      break;
    case "remove":
      modal(
        "删除订阅",
        `<p>删除「${esc(s.feeds[i].label)}」及其节点缓存？节点变化会重启内核，可能中断连接。</p>`,
        () => send(op, i),
        "删除",
      );
      break;
    case "clear":
      modal(
        "清空守护记录",
        "<p>清空本地事件？保留订阅与节点评分。</p>",
        () => send(op),
        "清空",
      );
      break;
    case "take":
      if (s.take) send(op, false);
      else
        modal(
          "允许接管系统代理？",
          `<p>有健康节点时，当前用户的 Windows 代理将指向 127.0.0.1:17897。匹配 codex.exe 的连接走所选节点，其他连接尝试沿用原代理或直连。</p>
        <p>会影响遵循系统代理的其他程序，已有连接可能中断。授权持续到你关闭接管。</p>`,
          () => send(op, true),
          "允许接管",
        );
      break;
    case "startup":
      send(op, !s.startup);
      break;
    case "pin":
      send(op, Number(i) === s.pin ? "" : i);
      break;
    case "update":
      if (s.owned)
        modal(
          "更新订阅",
          "<p>如果节点发生变化，内核将重启，已有连接可能中断。</p>",
          () => send(op, i),
          "更新",
        );
      else send(op, i);
      break;
    case "pause":
    case "scan":
      send(op);
      break;
  }
});
$("#search input").oninput = (e) => {
  query = e.target.value.trim().toLowerCase();
  $("main").scrollTop = 0;
  render();
};
$("#search select").onchange = (e) => {
  sort = e.target.value;
  render();
};
const fresh = (n) =>
  n?.delay != null &&
  Date.now() / 1000 - n.last < 180 &&
  !(n.quarantine > Date.now() / 1000);
function mode(n) {
  if (s.paused) return ["已暂停", "muted"];
  if (!s.core) return ["缺少内核", "amber"];
  if (!s.nodes.length) return [s.busy ? "正在导入" : "待导入", "muted"];
  if (!s.running) return [s.codex ? "正在启动" : "待机中", "muted"];
  if (!n) return [s.pending || s.inflight ? "正在测速" : "无可用节点", "amber"];
  if (n.fail > 0) return ["线路预警", "amber"];
  if (s.verifying || !fresh(n)) return ["复测中", "blue"];
  if (s.owned) return ["已接管", "good"];
  return [s.take ? "等待接管" : "观察中", "blue"];
}
function home(n, status, tone) {
  const pause = btn("pause", "play", "恢复守护", "恢复守护", false, "primary");
  if (s.paused)
    return empty(
      "circle-pause",
      "守护已暂停",
      s.owned ? "代理尚未释放，请检查守护记录" : "自动测速已停止",
      pause,
    );
  if (!s.core)
    return empty(
      "unplug",
      "未找到 Mihomo",
      "请将可信的 mihomo.exe 放在程序旁",
      btn("goto:settings", "settings-2", "设置", "设置", false, "primary"),
    );
  if (!s.nodes.length)
    return `<div class="empty welcome"><img src="welcome.png" alt=""><h2>${s.busy ? "正在验证订阅" : "添加第一条订阅"}</h2>
    <small>Clash · Surge · Base64 · URI 列表</small>
    ${btn("add", s.busy ? "refresh-cw" : "plus", "导入订阅", s.busy ? "正在导入" : "导入订阅", s.busy, "primary" + (s.busy ? " spin" : ""))}</div>`;
  if (!s.running)
    return empty(
      "radio",
      s.codex ? "正在等待内核" : "等待 Codex 启动",
      `已导入 ${s.nodes.length} 个节点`,
      btn("goto:nodes", "server", "查看节点", "查看节点", false, "primary"),
    );
  if (!n) {
    const tested = s.nodes.filter((v) => v.last).length;
    return empty(
      "radar",
      status,
      `已测 ${tested} / ${s.nodes.length} · ${s.busy ? "正在更新订阅" : "尚无健康候选"}`,
      btn("goto:nodes", "server", "查看节点", "查看节点", false, "primary"),
    );
  }
  const usable = s.nodes.filter(fresh).length;
  const age = Math.max(0, Math.floor(Date.now() / 1000 - n.last));
  const note = s.owned
    ? `匹配连接 ${s.connections ?? "待采样"} · ${s.connections > 0 ? "暂缓择优切换" : "进程分流"}`
    : s.take
      ? "已授权，等待健康线路"
      : "正在评估线路 · 未更改代理";
  const advice = !s.take && !s.owned && s.ready && fresh(n);
  return `<div class="live">
    <div class="row"><span class="indicator ${tone}"><i class="dot ${tone}"></i>${status}</span><small>${s.owned ? "所选节点" : "候选节点"} · 目标站探测</small></div>
    <div class="readout"><b>${fresh(n) ? n.delay : "--"}</b><span>ms</span><small>${n.last ? age + " 秒前" : "等待采样"}</small></div>
    <div class="plot"><canvas aria-label="所选节点最近的目标站探测耗时"></canvas>${s.trend.length < 2 ? "<small>等待更多样本</small>" : ""}</div>
    <div class="stats">
      <div><small>抖动</small><b>${s.trend.filter((t) => t[1] != null).length >= 2 ? n.jitter + " ms" : "--"}</b></div>
      <div><small>成功率</small><b>${n.ok}%</b></div>
      <div title="最近 3 分钟内通过探测的节点"><small>近期可用</small><b>${usable} / ${s.nodes.length}</b></div>
    </div>
    <button class="route" data-cmd="goto:nodes" title="查看节点与评分">${icons[s.pin === s.current ? "lock-keyhole" : "route"]}<span class="grow"><span class="truncate">${esc(n.name)}</span><small class="truncate">${esc(n.source)} · ${esc(n.proto.toUpperCase())} · ${n.score} 分</small></span>${icons["chevron-right"]}</button>
    ${advice ? btn("goto:settings", "eye", "前往设置评估接管", "采样稳定，可在设置中评估接管" + icons["chevron-right"], false, "note advice") : `<div class="note">${icons[s.owned ? "shield-check" : "eye"]}${note}</div>`}
    </div>`;
}
function draw() {
  const c = $("canvas");
  if (!c || !c.clientWidth) return;
  const w = c.clientWidth,
    h = c.clientHeight,
    d = devicePixelRatio,
    ctx = c.getContext("2d");
  c.width = Math.round(w * d);
  c.height = Math.round(h * d);
  ctx.scale(d, d);
  ctx.lineWidth = 1;
  ctx.strokeStyle = "#ffffff14";
  ctx.setLineDash([3, 4]);
  for (const y of [8, h / 2, h - 8]) {
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(w, y);
    ctx.stroke();
  }
  const t = s.trend;
  if (t.length < 2) return;
  const ms = t.map((v) => v[1]).filter((v) => v != null);
  const max = Math.max(120, ...ms) * 1.14,
    min = Math.max(0, Math.min(...ms, 100) * 0.55);
  const fill = ctx.createLinearGradient(0, 0, 0, h);
  fill.addColorStop(0, "#84f1c744");
  fill.addColorStop(1, "#84f1c700");
  const x = (i) => 4 + ((w - 9) * i) / (t.length - 1),
    y = (v) => 6 + ((h - 12) * (max - v)) / (max - min);
  ctx.setLineDash([]);
  ctx.lineJoin = "round";
  ctx.lineCap = "round";
  let start = null;
  t.forEach(([, v], i) => {
    if (v == null) {
      ctx.fillStyle = "#f6c782";
      ctx.fillRect(x(i) - 1, h - 10, 2, 6);
      return;
    }
    if (start === null) {
      start = i;
      ctx.beginPath();
      ctx.moveTo(x(i), y(v));
    } else ctx.lineTo(x(i), y(v));
    if (t[i + 1]?.[1] == null) {
      ctx.lineWidth = 1.9;
      ctx.strokeStyle = "#84f1c7";
      ctx.stroke();
      ctx.lineTo(x(i), h);
      ctx.lineTo(x(start), h);
      ctx.closePath();
      ctx.fillStyle = fill;
      ctx.fill();
      ctx.beginPath();
      ctx.arc(x(i), y(v), i === t.length - 1 ? 3.5 : 2, 0, 2 * Math.PI);
      ctx.fillStyle = "#84f1c7";
      ctx.fill();
      start = null;
    }
  });
}
function nodes() {
  const list = s.nodes
    .map((n, i) => ({ ...n, i }))
    .filter((n) =>
      [n.name, n.proto, n.source].join(" ").toLowerCase().includes(query),
    );
  list.sort((a, b) =>
    sort === "name"
      ? a.name.localeCompare(b.name, "zh-CN")
      : sort === "delay"
        ? (a.delay ?? Infinity) - (b.delay ?? Infinity)
        : Number(fresh(b)) - Number(fresh(a)) || b.score - a.score,
  );
  const busy = s.pending + s.inflight;
  const head = `<div class="listbar"><span>${list.length} 个节点${busy ? ` · 待测 ${busy}` : ""}</span>${btn("scan", "refresh-cw", "全量测速", "全量测速", !s.running || s.pending > 0)}</div>`;
  return (
    head +
    `<div class="inside">${
      list
        .map((n) => {
          const pinned = n.i === s.pin;
          const value = fresh(n)
            ? `${n.delay} ms`
            : n.quarantine > Date.now() / 1000
              ? "暂时隔离"
              : n.fail
                ? "未通过"
                : n.last
                  ? "已过期"
                  : "待测";
          return `<div class="line ${n.i === s.current ? "selected" : ""}">
      <div class="grow"><h3 class="truncate" title="${esc(n.name)}">${esc(n.name)}</h3><small class="truncate">${esc(n.source)} · ${esc(n.proto.toUpperCase())}${n.last ? " · " + n.ok + "%" : ""}</small></div>
      <div class="measure ${fresh(n) ? "good" : "muted"}">${value}<small>${n.last ? n.score + " 分" : ""}</small></div>
      ${btn(`pin:${n.i}`, pinned ? "lock-keyhole" : "lock-keyhole-open", pinned ? "解除锁定" : "锁定为首选", "", !pinned && !fresh(n), pinned ? "mint" : "")}
    </div>`;
        })
        .join("") || empty("search", "没有匹配的节点")
    }</div>`
  );
}
function feeds() {
  if (!s.feeds.length)
    return empty(
      "link-2",
      s.busy ? "正在验证订阅" : "尚未导入订阅",
      "Clash · Surge · Base64 · URI 列表",
      btn("add", "plus", "导入订阅", "导入订阅", s.busy, "primary"),
    );
  return `<div class="listbar">${btn("update", "refresh-cw", "全部更新", s.busy ? "更新中" : "全部更新", s.busy, s.busy ? "spin" : "")}${btn("add", "plus", "导入订阅", "导入订阅", s.busy, "mint")}</div>
    <div class="inside">${s.feeds
      .map((f, i) =>
        line(
          esc(f.label),
          `${esc(f.kind)} · ${f.count} 个节点${f.skipped ? " · 跳过 " + f.skipped : ""}<br>${time(f.updated)}`,
          `<div class="group">${btn("update:" + i, "refresh-cw", "更新订阅", "", s.busy)}${btn("remove:" + i, "trash-2", "删除订阅", "", s.busy)}</div>`,
        ),
      )
      .join("")}</div>`;
}
function events() {
  if (!s.history.length) return empty("history", "暂无守护记录");
  return `<div class="listbar"><span>${s.history.length} 条记录</span>${btn("clear", "trash-2", "清空记录", "清空")}</div>
    <div class="inside">${s.history.map(([t, msg]) => `<div class="event"><small>${time(t)}</small>${esc(msg)}</div>`).join("")}</div>`;
}
function settings() {
  return `<div class="inside settings">
    ${line("接管系统代理", s.owned ? `已接管 · 匹配连接 ${s.connections ?? "待采样"}` : s.take ? "已授权，等待健康线路" : "仅观察，不更改系统代理", toggle("take", "接管系统代理", s.take))}
    ${line("登录 Windows 时启动", "托盘待机，跟随 Codex 启停", toggle("startup", "登录 Windows 时启动", s.startup))}
    ${line("浮窗置顶", topmost ? "始终在其他窗口上方" : "跟随普通窗口层级", toggle("top", "浮窗置顶", topmost))}
    ${line("节点", `${s.nodes.length} 个节点 · ${s.saver ? "省电降频" : "常规测速"}`, btn("goto:nodes", "chevron-right", "节点"))}
    ${line("Mihomo 内核", s.running ? "运行中" : s.core ? "已找到" : "未找到", icons[s.core ? "circle-check" : "circle-alert"])}
    <small>Codex Network Guardian · v0.2.0</small></div>`;
}
function render() {
  const n = s.nodes[s.current],
    [label, tone] = mode(n);
  const error = localError || (dismissed !== s.error ? s.error : "");
  const ready = fresh(n) && !s.paused && s.running;
  if (innerHeight < 120) {
    html(
      "#pill",
      `${mark}<div class="grow"><b class="truncate ${error ? "amber" : tone}">${error ? "需检查" : label}</b><small class="truncate">${ready ? (s.owned ? "所选节点" : "候选节点") : s.codex ? "Codex 已运行" : "Codex 未运行"}</small></div>
      <strong>${ready ? n.delay : "--"} <span>ms</span></strong>${btn("expand", "chevron-down", "展开浮窗")}`,
    );
    return;
  }
  html(
    "#brand",
    `${page === "home" ? mark : btn("goto:home", "arrow-left", "返回")}<h1>${names[page]}</h1>`,
  );
  html(
    "#windowTools",
    btn(
      "top",
      "pin",
      topmost ? "取消置顶" : "置顶",
      "",
      false,
      "",
      `aria-pressed="${topmost}"`,
    ) +
      btn("fold", "minimize-2", "收起浮窗") +
      btn("hide", "minus", "隐藏到托盘"),
  );
  $("#warning").hidden = !error;
  html(
    "#warning",
    error ? `<span>${esc(error)}</span>${btn("dismiss", "x", "关闭提示")}` : "",
  );
  $("#search").hidden = page !== "nodes";
  const content =
    page === "home"
      ? home(n, label, tone)
      : { nodes, feeds, events, settings }[page]();
  html("main", content);
  const footerStatus = s.codex
    ? "Codex 已运行"
    : s.running && s.remaining
      ? `${s.remaining} 秒后待机`
      : "Codex 未运行";
  const tools = [
    ["feeds", "link-2", "订阅"],
    ["events", "history", "守护记录"],
    ["settings", "settings-2", "设置"],
  ];
  html(
    "footer",
    `<span class="indicator"><i class="dot ${s.codex ? "good" : "muted"}"></i>${footerStatus}</span><div class="group">
    ${tools.map(([key, icon, title]) => btn("goto:" + key, icon, title, "", false, page === key ? "active" : "")).join("")}
    ${btn("pause", s.paused ? "play" : "pause", s.paused ? "恢复守护" : "暂停守护", "", false, s.paused ? "mint" : "")}</div>`,
  );
  draw();
}
async function poll() {
  const seq = ++lastPoll;
  try {
    const data = await invoke("status");
    if (!data || seq !== lastPoll) return;
    if (!data.error) dismissed = "";
    s = data;
    render();
    const xy = [window.screenX, window.screenY].join(",");
    if (prevPosition !== xy) {
      if (prevPosition) positionChanged = Date.now();
      prevPosition = xy;
    } else if (positionChanged && Date.now() - positionChanged >= 700) {
      positionChanged = 0;
      widget("settle");
    }
  } catch (err) {
    localError = "暂时无法读取守护状态";
    console.error(err);
  }
}
widget("state");
poll();
setInterval(poll, 1000);

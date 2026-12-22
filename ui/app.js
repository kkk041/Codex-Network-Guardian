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
  check: "连接检查",
  rules: "上网规则",
};
const scopes = { device: "整台电脑", codex: "仅 Codex" };
const policies = { smart: "智能分流", direct: "默认直连", proxy: "默认代理" };
const targets = { daily: "日常上网", codex: "Codex", direct: "直连" };
const descriptions = {
  smart: "常见国内网站直连，AI 网站走 Codex，其他走日常",
  direct: "其他网站直接访问，不经过节点",
  proxy: "其他网站都走日常线路",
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
  track = "daily",
  snapshot,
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
function project(data) {
  snapshot = data;
  if (!data.lanes[track]) track = "codex";
  s = { ...data, ...data.lanes[track] };
  if (page === "rules" && !s.lanes.daily) go("settings");
  else render();
}
const device = () => s.routing.scope === "device";
const restartNote = () =>
  s.owned ? "<p>更改后需要重新连接。请先等下载或对话结束。</p>" : "";
function choices(key, list, current) {
  return `<div class="choices">${Object.entries(list)
    .map(([value, text]) =>
      btn(
        `${key}:${value}`,
        null,
        text,
        text,
        false,
        "",
        `aria-pressed="${value === current}"`,
      ),
    )
    .join("")}</div>`;
}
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
  if (!e.target.closest("input, .event")) e.preventDefault();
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
  if (e.key === "F1") {
    e.preventDefault();
    openGuide();
    return;
  }
  if (e.key !== "Escape" || $("dialog").open) return;
  if (page !== "home") go("home");
  else widget(innerHeight < 120 ? "hide" : "fold");
});
async function openGuide() {
  let topic = page;
  if ($("#url")) topic = "feeds";
  else if (innerHeight < 120) topic = "window";
  else if (page === "home") {
    if (s?.paused) topic = "window";
    else if (s && !s.core) topic = "trouble";
    else topic = s?.nodes.length ? "metrics" : "start";
  }
  try {
    await invoke("open_guide", { topic });
  } catch (err) {
    localError = String(err);
    if (s) render();
  }
}
document.addEventListener("click", (e) => {
  const cmd = e.target.closest("[data-cmd]")?.dataset.cmd;
  if (!cmd || !s) return;
  const [op, i] = cmd.split(":");
  switch (op) {
    case "guide":
      openGuide();
      break;
    case "track":
      track = i;
      $("main").scrollTop = 0;
      project(snapshot);
      break;
    case "scope":
      if (i !== s.routing.scope)
        modal(
          `改为${scopes[i]}？`,
          `<p>${i === "device" ? "使用 Windows 系统代理的应用会按上网规则分开走。日常上网和 Codex 分别选节点。" : "只为识别到的 Codex 连接选节点。其他应用沿用原来的上网方式。整机规则会保留，但不生效。"}</p>
           <p>切换范围后代理会关闭，请确认范围后重新开启代理。</p>${restartNote()}`,
          () => send(op, i),
          "切换范围",
        );
      break;
    case "policy":
      if (i !== s.routing.policy)
        modal(
          `改为${policies[i]}？`,
          `<p>${descriptions[i]}。你添加的规则和 Codex 专用线路优先。</p>${restartNote()}`,
          () => send(op, i),
          "确认更改",
        );
      break;
    case "rule":
      modal(
        "添加上网规则",
        `<label for="kind">按什么来分</label><select id="kind"><option value="domain">网站域名</option><option value="app">应用文件名</option></select>
         <label for="value" id="valueLabel">网站域名（包括子域名）</label><input id="value" placeholder="例如 example.com" required maxlength="253" autocomplete="off" spellcheck="false">
         <label for="target">上网方式</label><select id="target"><option value="daily">走日常线路</option><option value="codex">走 Codex 线路</option><option value="direct">直接访问，不经过节点</option></select>${restartNote()}`,
        () =>
          send(
            op,
            JSON.stringify({
              kind: $("#kind").value,
              value: $("#value").value.trim(),
              target: $("#target").value,
            }),
          ),
        "添加",
      );
      $("#kind").onchange = () => {
        const app = $("#kind").value === "app";
        $("#valueLabel").textContent = app
          ? "程序文件名（不用填路径）"
          : "网站域名（包括子域名）";
        $("#value").placeholder = app ? "例如 chrome.exe" : "例如 example.com";
        $("#value").focus();
      };
      break;
    case "unrule":
      modal(
        "删除这条规则？",
        `<p>「${esc(s.routing.rules[i].value)}」会改用下一条匹配的规则或默认方式。</p>${restartNote()}`,
        () => send(op, i),
        "删除",
      );
      break;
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
        <small>请粘贴供应商给你的订阅链接。链接会用你的 Windows 账户加密保存。</small>${restartNote()}`,
        () => send("add", $("#url").value.trim(), $("#label").value.trim()),
        "验证并导入",
      );
      break;
    case "remove":
      modal(
        "删除订阅",
        `<p>删除「${esc(s.feeds[i].label)}」和它提供的节点？这不会取消你在供应商那里的套餐。</p>${restartNote()}`,
        () => send(op, i),
        "删除",
      );
      break;
    case "clear":
      modal(
        "清空守护记录",
        "<p>清空这台电脑上的守护记录？订阅和节点得分会保留。</p>",
        () => send(op),
        "清空",
      );
      break;
    case "take":
      if (s.take) send(op, false);
      else
        modal(
          "开启 Guardian 代理？",
          `<p>${device() ? `整台电脑 · ${policies[s.routing.policy]}。日常和 Codex 两条线路都通过检查后，才会切换 Windows 系统代理。` : "仅 Codex。其他应用可能仍需原代理。要替代 GW，请先改为「整台电脑」。"}</p>
          <p>先别退出 GW。切换到 127.0.0.1:17897 后，请新开网页和短对话，再看「连接检查」。</p>
          <small>开启会继续守护。暂停或退出时尝试换回原设置；下次启动仍会自动连接，直到你关掉代理开关。</small>`,
          () => send(op, true),
          "确认开启",
        );
      break;
    case "startup":
      send(op, !s.startup);
      break;
    case "pin":
      send(op, Number(i) === s.pin ? "" : i, track);
      break;
    case "update":
      if (s.owned)
        modal(
          "更新订阅",
          "<p>如果节点有变化，需要重新连接。请先等下载或对话结束。</p>",
          () => send(op, i),
          "更新",
        );
      else send(op, i);
      break;
    case "pause":
      send(op);
      break;
    case "scan":
      send(op, "", track);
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
const watched = {browser: "浏览器", codex: "Codex", switch: "CC Switch"};
const onOld = (p) => p === 7897 || (p && p === s.diagnostics?.old);
function oldApps() {
  return Object.keys(watched).filter(key => s.diagnostics?.[key]?.ports?.some(onOld));
}
function mode() {
  const d = s.diagnostics;
  if (s.owned && (s.paused || !s.take || !s.running || d?.mode !== "guardian" || d.entry !== true))
    return ["连接异常", "amber"];
  if (s.paused) return ["已暂停", "muted"];
  if (!s.core) return ["缺少代理组件", "amber"];
  if (!s.nodes.length) return [s.busy ? "正在导入" : "还没导入订阅", "muted"];
  if (!s.take) return ["未开启代理", "muted"];
  if (!s.running && !device() && !s.codex) return ["等待 Codex", "muted"];
  const lanes = device() ? [s.lanes.daily, s.lanes.codex] : [s.lanes.codex];
  if (lanes.some(l => l?.entryFailed)) return ["线路重试中", "amber"];
  if (!s.owned || lanes.some(l => !l?.entryOk || l.current == null || l.verifying))
    return ["正在连接", "blue"];
  return oldApps().length ? ["仍在用原代理", "amber"] : ["代理已开启", "good"];
}
const startButton = () => btn("take", "play", "开启代理", "开启代理", false, "primary");
const checkButton = () => btn("goto:check", "radar", "连接检查", "连接检查", false, "advice");
function check() {
  const d = s.diagnostics ?? {};
  const old = oldApps();
  const windows = {guardian: "127.0.0.1:17897", local: `原代理 · ${d.old ?? "端口未知"}`, off: "未开启系统代理", pac: "自动配置脚本", other: "其他代理"}[d.mode] ?? "暂时读不到设置";
  const badge = (ok) => ok ? `<span class="good">${icons["circle-check"]}</span>` : "";
  const lane = (k) => {
    const l = s.lanes[k];
    if (!l) return "";
    const ok = s.running && d.entry && l.entryOk && !l.entryFailed && !l.verifying;
    return line(targets[k] + "线路", !s.running ? "代理组件未运行" : l.entryFailed ? "没连上，正在重试" : ok ? "已通过代理入口测试" : l.checking ? "正在检查" : "等待验证", badge(ok));
  };
  const routes = s.routes ?? [];
  return `<div class="inside settings checks">
    <div class="check-tip ${old.length || !device() ? "amber" : ""}">${old.length ? `${old.map(k => watched[k]).join("、")} 仍在使用原代理，请先不要退出 GW。` : !device() ? "仅 Codex 模式可能依赖原代理，不能直接替代 GW。" : d.mode !== "guardian" || !s.owned ? "Windows 还没切到 Guardian，先别退出原代理。" : "新开网页和短对话，核对下方端口。没看到连接不代表已经切换。"}</div>
    ${line("Windows 系统代理", windows, badge(d.mode === "guardian" && s.owned))}
    ${line("Guardian 入口 · 17897", d.entry == null ? "暂时无法确认" : d.entry ? "本次启动的代理组件正在监听" : "尚未确认入口可用", badge(d.entry))}
    ${lane("daily")}${lane("codex")}
    ${Object.entries(watched).map(([k, label]) => {
      const a = d[k], ports = a?.ports ?? [];
      const desc = !a ? "暂时读不到连接" : !a.running ? "未运行" : !ports.length ? "暂时没观察到连接" : ports.map(p => `${p} · ${onOld(p) ? "原代理" : p === 17897 ? d.entry ? "Guardian" : "入口待确认" : "本地转发"}`).join("，");
      return line(label, ports.some(onOld) ? `<span class="amber">${desc}</span>` : desc, "");
    }).join("")}
    ${d.old ? line(`原代理 · ${d.old}`, d.oldListening == null ? "暂时无法确认" : d.oldListening ? "端口还在运行" : "端口已关闭", "") : ""}
    <h3 class="check-caption">当前分流</h3>
    ${routes.map(([host, target]) => line(esc(host), targets[target] ?? "其他", "")).join("") || "<small>暂时没观察到网站连接</small>"}
    </div>`;
}
function home(n, status, tone) {
  const pause = btn("pause", "play", "继续守护", "继续守护", false, "primary");
  if (s.paused && (s.take || s.owned || !s.nodes.length))
    return empty(
      "circle-pause",
      "守护已暂停",
      s.owned ? "还没换回原来的网络，请查看守护记录" : "已停止自动测速",
      pause + checkButton(),
    );
  if (!s.core)
    return empty(
      "unplug",
      "找不到代理组件",
      "请完整解压便携包，确认程序旁有 mihomo.exe",
      btn(
        "guide",
        "circle-question-mark",
        "使用说明",
        "使用说明",
        false,
        "primary",
      ),
    );
  if (!s.nodes.length)
    return `<div class="empty welcome"><img src="welcome.png" alt=""><h2>${s.busy ? "正在检查订阅" : "添加第一条订阅"}</h2>
    <small>支持 Clash、Surge 和常见通用订阅</small>
    ${btn("add", s.busy ? "refresh-cw" : "plus", "导入订阅", s.busy ? "正在导入" : "导入订阅", s.busy, "primary" + (s.busy ? " spin" : ""))}</div>`;
  if (!s.running)
    return empty(
      "radio",
      s.paused ? "未开启代理" : status,
      `已导入 ${s.nodes.length} 个节点 · ${s.paused ? "守护已暂停" : !device() && !s.codex ? "等待 Codex 启动" : "正在启动代理组件"}`,
      (s.take ? "" : startButton()) + checkButton(),
    );
  if (!n) {
    const tested = s.nodes.filter((v) => v.last).length;
    return empty(
      "radar",
      status,
      `已测 ${tested} / ${s.nodes.length} · ${s.busy ? "正在更新订阅" : s.owned ? "这条线路暂时不能用" : "还没找到能用的节点"}`,
      (s.take ? btn("goto:nodes", "server", "查看节点", "查看节点", false, "primary") : startButton()) + checkButton(),
    );
  }
  const usable = s.nodes.filter(fresh).length;
  const age = Math.max(0, Math.floor(Date.now() / 1000 - n.last));
  const note = oldApps().length && s.owned ? "先别退出原代理" : s.owned
    ? s.connections == null
      ? "正在检查哪些连接用了这条线路"
      : s.connections > 0
        ? `${s.connections} 个连接正在用`
        : "暂时没观察到连接"
    : "验证通过后再切换";
  const advice = !s.take && !s.owned;
  return `<div class="live">
    <div class="row"><span class="indicator ${tone}"><i class="dot ${tone}"></i>${status}</span><small>${track === "daily" ? "网页测试延迟" : "ChatGPT 测试延迟"}</small></div>
    <div class="readout"><b>${fresh(n) ? n.delay : "--"}</b><span>毫秒</span><small>${n.last ? age + " 秒前测得" : "等待测速"}</small></div>
    <div class="plot"><canvas aria-label="这个节点最近的延迟变化"></canvas>${s.trend.length < 2 ? "<small>再测几次就会显示曲线</small>" : ""}</div>
    <div class="stats">
      <div><small>延迟波动</small><b>${s.trend.filter((t) => t[1] != null).length >= 2 ? n.jitter + " 毫秒" : "--"}</b></div>
      <div><small>成功率</small><b>${n.ok}%</b></div>
      <div title="最近 3 分钟测过、最后一次能连上的节点"><small>可用节点</small><b>${usable} / ${s.nodes.length}</b></div>
    </div>
    <button class="route" data-cmd="goto:nodes" title="查看节点与评分">${icons[s.pin === s.current ? "lock-keyhole" : "route"]}<span class="grow"><span class="truncate">${esc(n.name)}</span><small class="truncate">${esc(n.source)} · ${esc(n.proto.toUpperCase())} · ${n.score} 分</small></span>${icons["chevron-right"]}</button>
    <div class="row check-row">${advice ? startButton() : `<div class="note">${icons[tone === "good" ? "shield-check" : "eye"]}${note}</div>`}${checkButton()}</div>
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
  const head = `<div class="listbar"><span>${list.length} 个节点${busy ? ` · 还有 ${busy} 个要测` : ""}</span>${btn("scan", "refresh-cw", "全部测一次", "全部测一次", !s.running || s.pending > 0)}</div>`;
  return (
    head +
    `<div class="inside">${
      list
        .map((n) => {
          const pinned = n.i === s.pin;
          const value = fresh(n)
            ? `${n.delay} 毫秒`
            : n.quarantine > Date.now() / 1000
              ? "先跳过"
              : n.fail
                ? "没连上"
                : n.last
                  ? "需要重测"
                  : "还没测";
          return `<div class="line ${n.i === s.current ? "selected" : ""}">
      <div class="grow"><h3 class="truncate" title="${esc(n.name)}">${esc(n.name)}</h3><small class="truncate">#${n.i + 1} · ${esc(n.source)} · ${esc(n.proto.toUpperCase())}${n.last ? " · " + n.ok + "%" : ""}</small></div>
      <div class="measure ${fresh(n) ? "good" : "muted"}">${value}<small>${n.last ? n.score + " 分" : ""}</small></div>
      ${btn(`pin:${n.i}`, pinned ? "lock-keyhole" : "lock-keyhole-open", pinned ? "改回自动选择" : "优先用这个节点", "", !pinned && !fresh(n), pinned ? "mint" : "", `aria-pressed="${pinned}"`)}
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
      s.busy ? "正在检查订阅" : "还没导入订阅",
      "支持 Clash、Surge 和常见通用订阅",
      btn("add", "plus", "导入订阅", "导入订阅", s.busy, "primary"),
    );
  return `<div class="listbar">${btn("update", "refresh-cw", "全部更新", s.busy ? "更新中" : "全部更新", s.busy, s.busy ? "spin" : "")}${btn("add", "plus", "导入订阅", "导入订阅", s.busy, "mint")}</div>
    <div class="inside">${s.deferred ? '<small class="blue">新节点已下载，等当前连接结束后再换。</small>' : ""}${s.feeds
      .map((f, i) =>
        line(
          esc(f.label),
          `${esc(f.kind)} · ${f.count} 个节点${f.skipped ? " · 跳过 " + f.skipped + " 个" : ""}<br>更新于 ${time(f.updated)}`,
          `<div class="group">${btn("update:" + i, "refresh-cw", "更新订阅", "", s.busy)}${btn("remove:" + i, "trash-2", "删除订阅", "", s.busy)}</div>`,
        ),
      )
      .join("")}</div>`;
}
function events() {
  if (!s.history.length) return empty("history", "还没有守护记录");
  return `<div class="listbar"><span>${s.history.length} 条记录</span>${btn("clear", "trash-2", "清空记录", "清空")}</div>
    <div class="inside">${s.history.map(([t, msg]) => `<div class="event"><small>${time(t)}</small>${esc(msg)}</div>`).join("")}</div>`;
}
function settings() {
  const { scope, policy, rules } = s.routing;
  return `<div class="inside settings">
    ${line("开启代理", mode()[0], toggle("take", "开启代理", s.take))}
    ${line("连接检查", "查看 Windows、浏览器和转发程序", btn("goto:check", "chevron-right", "连接检查"))}
    <div class="option"><h3>管理范围</h3>${choices("scope", scopes, scope)}<small>${device() ? "只影响使用 Windows 系统代理的应用" : "其他应用沿用原来的上网方式"}</small></div>
    ${
      device()
        ? `<div class="option"><h3>默认上网方式</h3>${choices("policy", policies, policy)}<small>${descriptions[policy]}</small></div>
    ${line("上网规则", rules.length ? `已添加 ${rules.length} 条规则` : "按应用或网站单独指定线路", btn("goto:rules", "chevron-right", "上网规则"))}`
        : ""
    }
    ${line("节点", `${s.nodes.length} 个节点 · ${s.saver ? "省电中，减少测速次数" : "正常测速频率"}`, btn("goto:nodes", "chevron-right", "节点"))}
    ${line("登录 Windows 时启动", "启动后显示在任务栏托盘", toggle("startup", "登录 Windows 时启动", s.startup))}
    ${line("浮窗置顶", topmost ? "始终显示在其他窗口上方" : "允许其他窗口盖住浮窗", toggle("top", "浮窗置顶", topmost))}
    ${line("代理组件 · Mihomo", s.running ? "正在运行" : s.core ? "已找到" : "没找到，请完整解压便携包", icons[s.core ? "circle-check" : "circle-alert"])}
    ${line("使用说明", "Codex Network Guardian · v0.4.0", btn("guide", "circle-question-mark", "使用说明"))}</div>`;
}
function rules() {
  const list = s.routing.rules;
  return `<div class="listbar"><span>${list.length} / 100 条 · 上面的优先</span>${btn("rule", "plus", "添加规则", "添加规则", s.busy || list.length >= 100, "mint")}</div>
  <div class="inside">${list.map((r, i) => line(esc(r.value), `${r.kind === "app" ? "应用" : "网站及子域名"} · ${targets[r.target]}`, btn("unrule:" + i, "trash-2", "删除规则", "", s.busy))).join("") || empty("settings-2", "还没有单独的规则", "当前使用" + policies[s.routing.policy])}</div>`;
}
function render() {
  const n = s.nodes[s.current],
    [label, tone] = mode();
  const error = localError || (dismissed !== s.error ? s.error : "");
  const ready = fresh(n) && !s.paused && s.running;
  if (innerHeight < 120) {
    html(
      "#pill",
      `${mark}<div class="grow"><b class="truncate ${error ? "amber" : tone}">${error ? "请查看提示" : label}</b><small class="truncate">${track === "daily" ? "网页测试延迟" : "AI 测试延迟"}</small></div>
      <strong>${ready ? n.delay : "--"} <span>毫秒</span></strong>${btn("expand", "chevron-down", "展开浮窗")}`,
    );
    return;
  }
  html(
    "#brand",
    `${page === "home" ? mark : btn(page === "rules" ? "goto:settings" : "goto:home", "arrow-left", "返回")}<h1>${names[page]}</h1>`,
  );
  html(
    "#windowTools",
    btn("guide", "circle-question-mark", "使用说明") +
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
  $("#tracks").hidden = !(
    device() &&
    (page === "nodes" ||
      (page === "home" && s.nodes.length && s.running && !s.paused))
  );
  html(
    "#tracks",
    choices("track", { daily: targets.daily, codex: targets.codex }, track),
  );
  const content =
    page === "home"
      ? home(n, label, tone)
      : { nodes, feeds, events, settings, rules, check }[page]();
  html("main", content);
  const footerStatus = device()
    ? `整台电脑 · ${policies[s.routing.policy]}`
    : s.codex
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
    `<span class="indicator"><i class="dot ${tone}"></i>${footerStatus}</span><div class="group">
    ${tools.map(([key, icon, title]) => btn("goto:" + key, icon, title, "", false, page === key ? "active" : "")).join("")}
    ${btn("pause", s.paused ? "play" : "pause", s.paused ? "继续守护" : "暂停守护", "", false, s.paused ? "mint" : "")}</div>`,
  );
  draw();
}
async function poll() {
  const seq = ++lastPoll;
  try {
    const data = await invoke("status");
    if (!data || seq !== lastPoll) return;
    if (!data.error) dismissed = "";
    project(data);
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

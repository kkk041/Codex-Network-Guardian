// The widget and the guide share the same labels and explanations.
const guardianStates = {
  active: {
    tone: "good", label: "正在守护",
    meaning: "最近 30 秒内，看到 Codex 通过当前线路连到了模型服务商。",
    action: "正常使用就好。连接一直开着时，即使你没打字，也可能一直显示这个状态。",
  },
  idle: {
    tone: "good", label: "空闲守护中",
    meaning: "这次打开 Codex 后，确认用过这条线路。至少 30 秒没再看到匹配的连接，但线路仍能测通。",
    action: "不用重启，也不用特意发消息。下次看到连接就会显示「正在守护」。下方时间是上次看到连接的时间。",
  },
  waiting: {
    tone: "quiet", label: "等你启动 Codex",
    meaning: "线路已经测通，还没看到 Codex 在运行。Guardian 会继续检查线路。",
    action: "需要用时，点浮窗里的「启动 Codex」。从原来的快捷方式打开，不一定会用上这条线路。",
  },
  opening: {
    tone: "quiet", label: "正在打开 Codex",
    meaning: "Guardian 已经开始启动 Codex，还在等它打开。",
    action: "先等几秒，不用重复点。一直没打开时，看看浮窗提示，确认已安装 Windows 商店版 Codex。",
  },
  first: {
    tone: "quiet", label: "等待首次连接",
    meaning: "Codex 已打开，但还没看到它通过当前线路连到服务商。重开 Codex、换线路或换服务商后会重新确认。",
    action: "可以发条短消息试试。一直没变化就点曲线下方看连接详情；如果不是从浮窗打开的，等任务结束后再从这里启动。",
  },
  old: {
    tone: "quiet", label: "还在用旧线路",
    meaning: "目前只看到了旧线路上的连接。已经打开的连接不会跟着新线路一起切换。",
    action: "让当前任务继续跑。等 Codex 下次建立连接，再看新线路是否用上了。",
  },
  slow: {
    tone: "warn", label: "正在优化线路",
    meaning: "当前线路最近 3 次测试都花了至少 1 秒。Guardian 正在比较备用线路。",
    action: "可以继续用。只有找到更快、更稳的线路，并且满足换线条件时才会换，不代表已经切换。",
  },
  retry: {
    tone: "warn", label: "没连上，正在重试",
    meaning: "刚才没能测通当前线路或本机入口，或者所有线路都试过了，暂时还没找到能用的。",
    action: "先等自动重试。一次测试失败不代表对话断了；连续失败时会尝试备用线路。",
  },
  failed: {
    tone: "bad", label: "线路都没连上",
    meaning: "订阅里的每条线路都连续测试失败至少 3 次。这不代表整台电脑都断网了。",
    action: "先看电脑能不能上网，再到「订阅」点「更新」。如果还是不行，检查订阅是否到期。",
  },
  checking: {
    tone: "warn", label: "正在核对连接",
    meaning: "暂时读不到连接信息，或还没确认本机入口是 Guardian 打开的。现在不能判断 Codex 走哪条线路。",
    action: "先等几秒。如果一直这样，点曲线下方查看连接详情，检查端口 17897 是否被其他程序占用。",
  },
  busy: {
    tone: "warn", label: "服务商有点忙",
    meaning: "服务商限制了请求，或网站暂时出错。Guardian 会保留当前线路，暂停测速约 1 分钟。",
    action: "等一分钟再看，不用反复刷新或换节点。",
  },
  local: {
    tone: "warn", label: "连接经过本机转发",
    meaning: "服务商地址指向本机或内网，或看到 Codex 连到了本机转发工具。Guardian 看不到后面走的是哪条线路。",
    action: "如果你在用 CC Switch 等工具，可以继续用，不必为了让状态变绿而关闭它。",
  },
  provider: {
    tone: "warn", label: "没找到服务商地址",
    meaning: "从 Codex 当前配置里读不到可用的模型服务商地址，所以还不能测试线路。",
    action: "检查 Codex 选的服务商和 HTTPS 地址。改好后等几秒，Guardian 会再读一次。",
  },
  dns: {
    tone: "warn", label: "地址还没查到",
    meaning: "暂时查不到服务商的公网地址。为了避免测错地方，Guardian 暂停了测速。",
    action: "先确认电脑能上网。一直查不到时，请检查服务商域名和电脑的 DNS 设置。",
  },
  preparing: {
    tone: "quiet", label: "正在找可用线路",
    meaning: "还在准备和测试线路。选好线路后，还要确认本机入口也能连通。",
    action: "等检查完成。刚启动、切换网络或电脑从睡眠中唤醒时，可能需要多等一会儿。",
  },
  off: {
    tone: "quiet", label: "还没开启守护",
    meaning: "订阅已保存，但 Guardian 现在没有为 Codex 提供专属线路。",
    action: "点「开启守护」。已经在跑的任务不会自动切过来，等它结束后再从浮窗启动 Codex。",
  },
  empty: {
    tone: "quiet", label: "还没添加订阅",
    meaning: "Guardian 还没有可以测试的线路。它不会自动读取其他代理软件里的节点。",
    action: "点「添加订阅」，粘贴供应商给的 HTTPS 订阅链接。不要填模型密钥。",
  },
  adding: {
    tone: "quiet", label: "正在读取订阅",
    meaning: "正在下载订阅，检查里面有哪些能用的线路。",
    action: "等它读完，不用重复添加。失败时检查链接是否完整、是否已过期。",
  },
  missing: {
    tone: "warn", label: "缺少线路组件",
    meaning: "找不到负责连接线路的 mihomo.exe，守护暂时无法启动。",
    action: "请完整解压便携包，确认 mihomo.exe 和主程序在同一文件夹，不用单独打开它。",
  },
  alert: {
    tone: "warn", label: "展开看提示",
    meaning: "浮窗收起时有一条提示需要查看，暂时用这句话代替线路状态。",
    action: "点右侧箭头展开，查看具体原因。关闭提示只会收起这条消息。",
  },
};

function guardianState(s, now = Date.now() / 1000) {
  const l = s.lane, d = s.diagnostics;
  if (!s.core) return "missing";
  if (!s.feeds.length) return s.busy ? "adding" : "empty";
  if (!s.enabled) return "off";
  if (s.local || d?.viaSwitch) return "local";
  if (!s.provider) return "provider";
  if (s.dns === false) return "dns";
  if (s.backoff) return "busy";
  if (s.unobserved || (s.running && !d?.entry)) return "checking";
  if (!s.running || !s.dns) return "preparing";
  if (l.allFailed) return "failed";
  if (l.retrying) return "retry";
  const confirmed = s.lastConfirmed > 0 && s.lastConfirmed <= now;
  if (s.codex && d.previousRoute && !confirmed) return "old";
  if (!s.ready || !l.verified)
    return l.total && l.tested === l.total && !l.available ? "retry" : "preparing";
  if (s.launching) return "opening";
  if (!s.codex) return "waiting";
  if (!confirmed) return "first";
  if (l.slow) return "slow";
  return now - s.lastConfirmed < 30 ? "active" : "idle";
}

# Codex Network Guardian · v0.5.0

Windows 上的 Codex 网络守护浮窗。为经过 Windows 系统代理且被识别为 `codex.exe` 的连接选择订阅线路，尽量减少健康连接被主动打断的情况。

![主浮窗、连接详情与折叠状态，示例数据](docs/界面预览.png)

[使用说明](docs/使用说明.md) · [第三方组件](docs/第三方组件.md)

## 快速开始

1. 等重要任务结束，保持原代理软件运行。完整解压便携包，双击 `Codex Network Guardian.exe`。不用单独运行 `mihomo.exe`。
2. 旧订阅会复制到新版独立的加密设置中。新用户点「添加订阅」，粘贴 HTTPS 订阅地址。
3. 点「开启守护」，核对提示并确认。检测到 Codex、线路和本机入口均验证通过后，才会临时切换 Windows 系统代理。
4. 发一条新消息，点浮窗里的线路查看详情。「线路已就绪」仅代表入口能用，「Codex 已接入」才表示观察到真实连接。浮窗右上角的问号打开离线说明。

**原代理需要保留吗？** 如果 Windows 原来使用本机 HTTP 代理，其他应用经 Guardian 的请求仍转给它；已经建立的旧连接也可能依赖它。请勿据此关闭 GW。若原来未启用代理，非 Codex 请求直连。切换、暂停、更新内核和退出仍可能影响依赖系统代理的应用。

## 稳定优先

- 近期目标站成功率、延迟波动、平均耗时、历史表现、一般连通性分别占 50、25、10、10、5 分。评分只用于选线，不代表模型响应速度。
- 活动连接、未知状态和刚空闲的 20 秒内暂停普通择优。至少 5 次样本、近期成功率不低于 90%、最近连续成功 3 次、领先至少 5 分且距上次切换至少 5 分钟，才考虑普通换线。
- 连续 3 次失败后尝试备用线路；没有可用线路时尝试换回原网络。全部线路持续失败时自动尝试更新已有订阅，更新失败保留旧列表。变更线路列表前再次检查是否空闲。
- 已建立的连接不能迁移。换线主要帮助后续请求，不会重放对话、续传已断开的回答或修复供应商服务故障。没有用个人订阅或真实长对话做线上验收。

## 范围与隐私

v0.5 移除了整机模式、日常线路、网站与应用规则、手动锁定节点和浏览历史界面。没有 TUN，不接管共享转发器的全部流量。Codex 通过本地 CC Switch 发出请求时，Guardian 不一定能覆盖后续连接。

订阅、守护设置、记录和线路成绩使用当前用户的 Windows DPAPI 加密。不会收集聊天正文、调用模型 API 或把浏览地址写入记录。入口验证使用 ChatGPT 的公开测试页，不是自定义服务商的接口测试。

## 构建与验证

需要 Windows x64、Rust MSVC、Visual Studio C++ Build Tools、Windows SDK 和 WebView2。前端静态资源在编译时嵌入。源码不含第三方二进制，请按[组件说明](docs/第三方组件.md)准备 Mihomo。

```powershell
cargo build --release --locked
cargo test --locked
# 指向本地可信的 Mihomo 可执行文件，再运行两项隔离集成测试
$env:CNG_MIHOMO_PATH = (Resolve-Path .\mihomo.exe).Path
cargo test --locked -- --include-ignored --test-threads=1
```

构建产物为 `target\release\codex-network-guardian.exe`。便携版未做代码签名。集成测试使用本机模拟代理和随机端口，覆盖进程规则、原代理回退、本机转发绕行、已有隧道保持和新请求换线，不写 Windows 系统代理。

`ui/app.js` 通过 Tauri 的 `action` 和 `status` 与 `src/main.rs` 通信。`src/guard.rs` 负责检测、评分、状态转换和更新；`src/core.rs` 管理独立 Mihomo 进程和唯一的 Codex 策略组；`src/diagnostics.rs` 核对本机连接与入口进程；`src/sub.rs` 解析订阅；`src/win.rs` 负责 Windows 代理备份、还原和加密。没有云端服务或独立数据库。

图标许可见 [Lucide-LICENSE.txt](Lucide-LICENSE.txt)。本项目为独立工具，不代表 OpenAI 或任何订阅供应商。

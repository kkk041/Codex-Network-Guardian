# Codex Network Guardian · v0.6.0

Windows 上的 Codex 网络守护浮窗。它为从浮窗启动的 Codex 准备专属代理，按模型服务商的网络表现选线，并检查 Codex 是否真的经过该线路。不接管整台电脑，不需要把 Windows 系统代理指向 Guardian。

![主浮窗、连接详情与折叠状态，示例数据](docs/界面预览.png)

[使用说明](docs/使用说明.md) · [第三方组件](docs/第三方组件.md)

## 快速开始

1. 等重要任务结束，正常退出 Codex。完整解压便携包，双击 `Codex Network Guardian.exe`，不必单独运行 `mihomo.exe`，也不用退出 GW。
2. 检查订阅。升级后保留可读取的旧订阅，不沿用旧版的开启授权。首次使用点「添加订阅」，粘贴 HTTPS 订阅链接。
3. 点「开启守护」并确认。等到「线路已就绪」，从浮窗点「启动 Codex」。目前支持 Windows 商店版，已经运行的 Codex 不会被重启或接管。
4. 在 Codex 发一条短消息，点曲线下方一行查看详情。**「已确认服务商连接」**表示最近 30 秒内观察到 Codex 通过当前节点连接配置中的服务商。「线路已就绪」只表示入口测通了。

暂停或退出 Guardian 会关闭专属入口，可能让依赖它的 Codex 断线。要切回原网络，先结束任务并退出 Codex，再从原快捷方式打开。浏览器等其他应用可能仍需要 GW。

## 稳定优先

- 每隔约 5 秒检查 Codex 配置。按服务商地址和节点分别保存成绩。默认推测的地址会单独标明。本机转发（例如 CC Switch）的下游出口无法确认。
- 通过节点访问服务商的 HTTPS 根地址，记录收到响应所需的时间。这个数字不是模型思考时间。401、403 只说明网络可达；遇到 429 或 5xx，暂停常规测速 1 分钟，不据此给节点扣分。
- 优先看成功率和延迟波动。正常换线需要至少 5 次样本、近期成功率不低于 90%、最近连续成功 3 次、领先至少 5 分。还要等连接空闲至少 20 秒，距上次切换至少 5 分钟。
- 连续 3 次失败后尝试备用线路。全部线路持续失败时自动尝试更新订阅，失败保留旧列表。换线主要帮助后续请求，不能续传已经断开的回答。

## 范围与隐私

Guardian 通过启动环境传递代理地址。只有进入本机代理且匹配 `codex.exe` 的外部连接使用所选节点。已打开的应用不受启动环境影响。不提供 TUN 或整机分流。仅在发现旧版留下的备份且系统仍指向旧入口时，尝试还原旧系统代理设置。

测速不附带接口路径、查询参数、对话或模型密钥，不调用模型推理接口。订阅、设置、记录和线路成绩使用当前 Windows 用户的 DPAPI 加密。请勿公开订阅链接或本地数据目录。

## 构建与验证

需要 Windows x64、Rust MSVC、Visual Studio C++ Build Tools、Windows SDK 和 WebView2。前端静态资源在编译时嵌入。源码不含第三方二进制，请按[组件说明](docs/第三方组件.md)准备 Mihomo。

```powershell
cargo build --release --locked
cargo test --locked
# 指向本地可信的 Mihomo 可执行文件，包含两项隔离集成测试
$env:CNG_MIHOMO_PATH = (Resolve-Path .\mihomo.exe).Path
cargo test --locked -- --include-ignored --test-threads=1
```

构建产物为 `target\release\codex-network-guardian.exe`。便携版未做代码签名。集成测试使用本机模拟代理和随机端口，覆盖进程规则、连接归属、本机转发、已有隧道保持和新请求换线。商店版启动、代理环境继承和真实对话仍需在目标电脑验收。

`ui/app.js` 通过 Tauri 的 `action` 和 `status` 与 `src/main.rs` 通信。`src/guard.rs` 负责守护、评分和更新；`src/provider.rs` 识别服务商；`src/core.rs` 管理独立 Mihomo 进程、探测和策略组；`src/diagnostics.rs` 核对本机连接归属；`src/sub.rs` 解析订阅；`src/win.rs` 负责启动、加密和旧设置还原。没有独立数据库。

图标许可见 [Lucide-LICENSE.txt](Lucide-LICENSE.txt)。本项目为独立工具，不代表 OpenAI 或任何订阅供应商。

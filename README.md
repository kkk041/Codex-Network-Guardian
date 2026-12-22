# Codex Network Guardian

Windows x64 上的独立网络守护浮窗，使用 Rust 和 Tauri 2 开发。驻留托盘时检测 `codex.exe`，按线路质量分批测速，在用户授权之后才接管系统代理。无需 MCP、开发服务器或额外的云端账户。

![守护浮窗、节点选择与胶囊模式。示例使用模拟节点和延迟。](docs/界面预览.png)

[使用说明](docs/使用说明.md) · [八项功能对照与验收范围](docs/八项功能对照.md)

## 快速开始

1. 使用 Windows x64 和 WebView2。运行便携版，或按下文编译。程序不捆绑代理内核，也不包含任何订阅。
2. 在「设置」确认已找到 **Mihomo**。查找顺序：程序同目录的 `mihomo.exe`、环境变量 `CNG_MIHOMO_PATH` 指定的绝对文件路径、从 Clash Verge 卸载注册表项定位的 `verge-mihomo.exe`。只使用可信文件，勿把程序放在他人可写的目录。
3. 导入 HTTPS 订阅，打开 Codex。支持 Clash 内嵌 `proxies`、Surge `[Proxy]`、Base64 和 URI 列表的常见子集。按返回内容解析，不依赖供应商品牌。
4. 默认先观察。确认目标站探测稳定、当前没有重要任务后，再按需开启「设置 → 接管系统代理」。需要自动待机时，单独开启「登录 Windows 时启动」。

**为什么不追逐最低延迟？** 短暂领先不值得打断已建立的连接。Guardian 综合近期连通性、目标站成功率、抖动、耗时与历史质量。匹配到活动连接时暂缓普通择优切换，确认故障时仍允许回退。

## 使用边界

- 观察模式会请求订阅和探测站点，但不会主动切换 Windows 系统代理。接管会修改当前用户的共享代理入口，不能保证只有 Codex 受影响。不要让多个客户端同时争抢系统代理。
- 数字是经节点发起的 HTTPS 探测耗时，不是模型响应时间。成功探测不能保证会话不中断，也不能迁移已经断开的回答流。
- 所有节点各自连续三次失败后才尝试重新拉取已有订阅。刷新失败保留旧缓存；过期的订阅令牌需由用户在供应商处重置。
- 订阅、节点缓存、事件记录、质量历史和代理备份使用当前 Windows 账户的 DPAPI 加密。不要在问题报告、截图、提交或日志中公开订阅地址。

## 构建与测试

使用 Windows、Rust MSVC 工具链、Visual Studio C++ Build Tools、Windows SDK 和 WebView2。前端静态资源随编译嵌入，无需 npm。在仓库根目录执行：

```powershell
cargo build --release --locked
cargo test --locked
```

默认产物为 `target\release\codex-network-guardian.exe`。额外的路由集成测试需要可用的 Mihomo，可通过环境变量配置；如用同目录方式，测试程序所在目录为 `target\debug\deps`。

```powershell
cargo test --locked -- --include-ignored
```

该测试启动独立内核及本地模拟代理，使用随机端口，不接管系统代理。v0.2.0 在 Rust 1.97.1、Mihomo v1.19.35 下进行了本地验证。便携版未做代码签名。

## 代码入口

`ui/app.js` 通过 Tauri 的 `action` 发命令、轮询 `status` 获取状态快照，通过 `widget` 操作浮窗。`src/main.rs` 注册命令并管理托盘；`src/floating.rs` 管理位置、折叠与置顶。`src/guard.rs` 串行处理检测结果、评分、切换和订阅刷新；`src/sub.rs` 解析和合并节点；`src/core.rs` 管理独立的 Mihomo 子进程；`src/win.rs` 处理系统代理、进程检测、登录启动和本地加密。没有独立数据库或业务后端。

## 第三方组件

界面图标的许可见 [Lucide-LICENSE.txt](Lucide-LICENSE.txt)。Rust 依赖及版本见 `Cargo.lock`。外部 Mihomo 内核由用户提供，受其自身许可约束。本项目为独立工具，不代表 OpenAI 或任何订阅供应商。

# Codex Network Guardian

Windows x64 桌面浮窗，使用 Rust 和 Tauri 2 开发。可以为日常上网和 Codex 分别选节点，也可以只在检测到 `codex.exe` 时工作。便携版附带 Mihomo，无需同时运行 GW、MCP 或开发服务器。需要自备有效的订阅。

![守护浮窗、节点选择与胶囊模式。示例使用模拟节点和延迟。](docs/界面预览.png)

[使用说明](docs/使用说明.md) · [八项功能对照与验收范围](docs/八项功能对照.md) · [第三方组件](docs/第三方组件.md)

## 快速开始

1. 升级时，先从托盘正常退出旧版。完整解压新版便携包，启动 `Codex Network Guardian.exe`。不要单独运行或移动 `mihomo.exe`。
2. 点「导入订阅」，给订阅起个名字，粘贴供应商提供的 HTTPS 直链。支持 Clash 内嵌节点、Surge 常用节点、Base64 和逐行节点链接等常见格式。
3. 新安装默认只测速。到「设置」选择「整台电脑」或「仅 Codex」。旧版升级保持「仅 Codex」。整机模式可以选智能分流、默认直连或默认代理，还可以单独指定应用和网站。
4. 先等手头的任务结束，记下原代理设置，确认没有其他客户端同时管理网络，再打开「管理网络」。等首页显示「正在管理网络」后，用新开的网页或短对话验证对应线路的连接数。
5. 点置顶按钮左边的 **?**，或在浮窗按 **F1**，打开当前功能的离线说明。也可从设置或托盘打开。支持按旧词搜索，例如“预警”“恢复”。

![使用说明窗口，左侧目录及搜索，右侧为操作步骤。](docs/使用说明预览.png)

**为什么不追逐最低延迟？** 短暂领先不值得打断已建立的连接。Guardian 综合近期连通性、目标站成功率、抖动、耗时与历史质量。匹配到活动连接时暂缓普通择优切换，确认故障时仍允许回退。

## 使用边界

- 「只测速」也会下载订阅和访问测试网站，但不主动更改 Windows 系统代理。授权后使用当前用户的系统代理，不是虚拟网卡（TUN），不能保证覆盖所有应用或严格按进程隔离。智能分流依靠有限的常用域名清单。
- 数字是经节点发起的 HTTPS 探测耗时，不是模型响应时间。成功探测不能保证会话不中断，也不能迁移已经断开的回答流。
- 任一线路的所有节点都各自连续三次失败且没有可用节点时，尝试更新已有订阅。更新失败保留旧列表。订阅地址失效后，仍需向供应商索取新链接。
- 订阅、节点缓存、事件记录、质量历史和代理备份使用当前 Windows 账户的 DPAPI 加密。不要在问题报告、截图、提交或日志中公开订阅地址。

## 构建与测试

使用 Windows、Rust MSVC 工具链、Visual Studio C++ Build Tools、Windows SDK 和 WebView2。前端静态资源随编译嵌入，无需 npm。在仓库根目录执行：

```powershell
cargo build --release --locked
cargo test --locked
```

默认产物为 `target\release\codex-network-guardian.exe`。源码仓库不含内核二进制文件，自行构建时请按[第三方组件说明](docs/第三方组件.md)准备 Mihomo。额外的路由集成测试可通过环境变量 `CNG_MIHOMO_PATH` 指定可信内核的绝对路径；如用同目录方式，测试程序所在目录为 `target\debug\deps`。

```powershell
cargo test --locked -- --include-ignored
```

该测试启动独立内核及本地模拟代理，使用随机端口，不更改系统代理。v0.3.0 在 Rust 1.97.1、Mihomo v1.19.35 下进行了本地验证。便携版未做代码签名。

## 代码入口

`ui/app.js` 通过 Tauri 的 `action` 发命令、轮询 `status` 获取状态快照，通过 `widget` 操作浮窗。`src/main.rs` 注册命令、管理托盘并通过 `open_guide` 打开 `ui/guide.html`；`src/floating.rs` 管理位置、折叠与置顶。`src/guard.rs` 分别处理两条线路的检测结果、评分、切换和订阅刷新；`src/routing.rs` 校验并生成分流规则；`src/sub.rs` 解析和合并节点；`src/core.rs` 管理独立的 Mihomo 子进程；`src/win.rs` 处理系统代理、进程检测、登录启动和本地加密。没有独立数据库或业务后端。

## 第三方组件

界面图标的许可见 [Lucide-LICENSE.txt](Lucide-LICENSE.txt)。Rust 依赖及版本见 `Cargo.lock`。便携包内单独运行的 Mihomo 及其对应源码与许可见[第三方组件](docs/第三方组件.md)。本项目为独立工具，不代表 OpenAI 或任何订阅供应商。

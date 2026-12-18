# Monorepo 布局与依赖边界

主线使用根 Cargo workspace 和 Cargo.lock。项目只在 Windows 开发和验证。根目录负责统一入口、依赖版本和检查。[媒体主机](../apps/media-host/README.md)和 [Rust 媒体探针](../experiments/rust-media-probe/README.md)各有独立的工作区和锁文件，常规 Rust 测试无需 GStreamer SDK。

```text
apps/
  tui/                     终端应用与呈现
  host/                    Windows 用户会话主机服务与局域网控制入口
  desktop/                 原生浮窗、焦点与独立虚拟屏实验
  media-host/              Rust + GStreamer、Rust Direct 和共用协议测试
crates/
  core/                    共享契约、状态机、Runtime 与 Backend 接口
  simulator/               模拟后端、场景与无界面验收
  emulator/                Android TV 设备后端、输入与系统恢复
  media/                   会话独占、媒体主机进程、反馈解析与播放证据
  input/                   输入回传协议、断线释放与 Windows 注入
experiments/
  rust-media-probe/        独立 Rust + GStreamer 合成信号实验
  legacy-control/          旧 C# 原型及其测试、solution
  stream/                  Python 媒体主机和串流脚本
    client/                Android TV Gradle 工程，包含 Kotlin、Java 和 C
  game-space/              虚拟显示和窗口控制脚本
docs/                      架构、契约、路线和实验记录
scripts/
  check.ps1                依赖方向、格式、Clippy、测试和场景验收
  test.ps1                 无设备与 Android TV 模拟器回归入口
Cargo.toml                 workspace 与共享配置
Cargo.lock                 锁定依赖
start.ps1                  默认 Rust TUI 入口
```

目录归属取决于责任：apps 放可交互产品入口；crates 放可复用 Rust 能力；experiments 放独立工具链的实验；每个模块的测试与模块一起保存。默认 Cargo member 为 apps/tui，完整检查必须使用 --workspace。

## 依赖方向

```text
apps/tui          → core / simulator / emulator
apps/host         → core / emulator / input
apps/desktop      → core / input / media
crates/simulator  → core
crates/emulator   → core / input / media
crates/media      → core
crates/input      → core
```

core 不反向依赖应用或后端，当前唯一外部依赖为 serde。simulator 实现 core 的 Backend，仅产生模拟证据；emulator 实现同一接口，执行实际 ADB/主机操作并转换客户端反馈。TUI 应用负责组装；view 模块仅接收 Snapshot 和显示参数，不访问 backend。状态判定与可用操作仍只有 core 一份实现。

`scripts/check.ps1` 根据 cargo metadata 校验内部依赖方向及 core 的依赖限制。增加 workspace member 时，应同时明确它的依赖策略。随后运行格式、Clippy、全部测试与模拟场景验收。检查过程没有设备 I/O。

```powershell
./start.ps1
./start.ps1 -Simulate
./scripts/check.ps1
```

## 后续扩展

原生桌面浮窗已存在，游戏空间通过独立脚本管理媒体进程。[Android TV 客户端](../experiments/stream/client/README.md)和 Windows 媒体进程仍在 experiments/stream 下。已完成的构建迁移和运行时整合计划见[架构回顾](architecture-review-2026-12-14.md)。

未来桌面应用通过 core 的 Command/Snapshot/Runtime 共用状态逻辑。媒体服务接入提供目录和播放资源，与桌面串流使用不同后端；不会把媒体库规则塞进 TUI 或绑定到 core 中的某个服务实现。Jellyfin 服务本身仍可作为外部部署的软件，接入代码以后再确定归属。

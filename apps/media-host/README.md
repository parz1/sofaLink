# Rust 媒体主机

本目录有两个可执行文件。无 GStreamer 的 `sofalink-direct.exe` 通过 `./scripts/rust-media.ps1 -Direct` 启动硬件自检，详见 [Direct 用法和性能对照](../../docs/direct-media.md)。Direct 可选 [UDP 视频纠错与 Opus 音频](../../docs/delivery.md)。下文介绍 GStreamer 后端。

`sofalink-media-host.exe` 是 Windows 下的可选媒体进程。它直接调用 GStreamer 原生库，替代 `experiments/stream/host.py` 的串流工作和 `probe-host.py` 的主机能力探测。控制程序、电视协议与 APK 不需要随媒体后端切换。日常入口默认使用 Direct。

## 使用

在仓库根目录使用 PowerShell 7。Windows 主线工程和此目录分别有独立的 Cargo.lock，均声明 Rust 1.88，实际使用 x64 MSVC Rust 1.96。普通控制层构建不链接 GStreamer。

```powershell
# Rust 协议与 JVM 样本交叉验证，无需 GPU 或原生 SDK
./scripts/test.ps1 -Suite Protocol -MediaBackend Rust

# 构建、Clippy、管线配置检查和插件预检
./scripts/rust-media.ps1 -Lint

# 一次只跑一套。需按模拟器指南准备 AVD、Android 工具、NVENC 和媒体环境
./scripts/test.ps1 -Suite All -MediaBackend Rust
./scripts/test.ps1 -Suite All -MediaBackend Python

# 在本次脚本及子进程内启用 Rust，可任选一个业务入口
./scripts/rust-media.ps1 -Run { ./host.ps1 }
./scripts/rust-media.ps1 -Run { ./start.ps1 -Emulator -TestSource }
./scripts/rust-media.ps1 -Run { ./desktop.ps1 }
```

桌面管理入口还需要先运行 `cargo build --locked -p sofalink-desktop` 并准备[虚拟显示环境](../desktop/README.md)。电视配对与设备验收依旧遵循[安全边界](../../SECURITY.md)。控制协议与媒体流未加密，仅适用于可信局域网。

GStreamer 构建路径使用 `local/tools/gst-python` 中 1.28.7 x64 wheel 提供的 DLL 和插件。首次构建通过 MSVC 的 dumpbin、lib 在 `local/rust-media-probe/wheel-target` 生成临时导入库。此方式跳过 pkg-config 版本检测，只供本地开发。Rust 串流本身不启动 Python。准备 wheel、运行自动化测试和 Python 对照仍需 Python。

已配置官方 GStreamer MSVC 运行库、开发包、插件、PATH 与 pkg-config 时，给 `rust-media.ps1` 或 Rust 模拟器套件添加 `-Sdk`，使用独立的 `local/rust-media-sdk` 输出目录。此路径仍待在干净安装上验证。仅需编译可用 `-BuildOnly`。

## 选择与回退

[启动脚本](../../scripts/rust-media.ps1)在运行块内设置 `SOFALINK_RUST_HOST` 为可执行文件绝对路径，结束后恢复原来的环境。没有覆盖项时，[共享媒体模块](../../crates/media/src/host.rs)启动 Direct。传入 `-MediaBackend Rust` 切换至 Rust + GStreamer，传入 `-MediaBackend Python` 切换至 Python + GStreamer。不会在同一会话暗中重启另一个后端。旧的独立脚本 `experiments/stream/run.ps1` 继续直接调用 Python。

## 协议和回归

- [主进程](src/main.rs)通过[共享入口](src/runtime.rs)启动，等待 GStreamer 进入 Playing 才发 `host_ready`。就绪仅表示主机已启动。控制层仍需收到电视实际视频呈现和音频播放反馈。每行一个 JSON 事件，带会话 ID 与进程内单调时间。标准输入收到 stop 或 EOF 即退出。主机能力探测使用 `--probe-request <请求文件>`，用合成画面分别验证 High 和 Baseline，支持的音频格式还需检查 WASAPI。
- [媒体管线](src/pipeline.rs)采用 D3D11、NV12 和 NVENC，保留电视 SDR709 与模拟器兼容色彩配置。TCP 5004 发送带长度头的 RTP。音频使用 TCP 5006，按视频首包的 90 kHz 时间戳计算偏移。音频发送线程与采集回调隔离，最多保留四个待发送包，重连丢弃积压。
- [反馈接收](src/feedback.rs)在 UDP 5005 校验来源、会话、分片和序号，处理时钟同步及关键帧请求。配置 `--diagnostics` 后输出主机与编码阶段的逐帧记录。目标设备为回环地址时，视频、音频和反馈都只绑定到本机。
- [网络测试](../../scripts/check_media_host.py)使用合成信号和本机套接字，检查编码、RTP、PCM、重连、过期消息、乱序分片和退出。[AVD 验收](../../docs/android-tv-emulator.md)覆盖遥控启动、播放退出和两次中断恢复。每次运行检查四段实际播放日志的后端身份。会话详情见 `local/sessions/`，恢复记录见 `local/avd-test/rust-recovery.log` 和 `python-recovery.log`。
- [迁移记录](../../docs/rust-media-host-investigation.md)区分已验证行为、性能指标和待验的实机路径。

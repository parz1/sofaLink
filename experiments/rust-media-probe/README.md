# Rust 调用 GStreamer 的 Windows 探针

验证 [Rust 媒体主机调研](../../docs/rust-media-host-investigation.md)中的第一步。本目录是独立 Cargo workspace，有自己的锁文件，普通 `cargo test --workspace` 和 `scripts/test.ps1` 不会编译它。它不接管正式会话，也不需要电视或 AVD。运行时会短暂占用 NVIDIA 编码器，请与正式串流和性能测试错开。

## 两种运行方式

以下命令从仓库根目录用 PowerShell 7 执行，使用 x64 MSVC 工具链、Rust 1.88 或以上。实际验证用 Rust 1.96。运行需要支持项目编码参数的 NVIDIA GPU 和驱动。

1. **本机验证用的临时路径。** 已有 `experiments/stream/setup.ps1 -GStreamer` 准备的 GStreamer 1.28.7 x64 wheel 文件和 Visual Studio C++ Build Tools 时，可以直接复用其中的原生 DLL。探针不启动 Python。

   ```powershell
   ./experiments/rust-media-probe/probe-wheel.ps1 -BuildOnly
   ./experiments/rust-media-probe/probe-wheel.ps1
   ```

   Wheel 缺少开发库和 pkg-config 元数据。脚本用 MSVC 的 dumpbin 和 lib 从本地 DLL 生成临时导入库，通过 system-deps 为这一次构建指定库名和搜索目录，结束后恢复环境变量。输出和插件缓存都在被 Git 忽略的 `local/rust-media-probe/wheel-target`。这个办法跳过 SDK 版本检查，仅用于本机实验，不能作为发行方案。

2. **正式 SDK 路径，待独立验证。** 从 [GStreamer 官方](https://gstreamer.freedesktop.org/data/pkg/windows/1.28.7/msvc/)准备同版 MSVC x86_64 开发与运行组件。使用干净的 PowerShell 会话，确保该 SDK 的 bin 在 PATH 前面，pkg-config 能定位同一 SDK 的 lib/pkgconfig。使用标准 Cargo 构建，不执行临时脚本。

   ```powershell
   pkg-config --modversion gstreamer-1.0 gstreamer-app-1.0 gstreamer-video-1.0
   cargo run --locked --manifest-path experiments/rust-media-probe/Cargo.toml
   ```

## 看到什么算通过

合成约一秒 720p30 测试图和 48 kHz 双声道测试音。程序只检查桌面采集、WASAPI 和 TCP 插件是否注册，实际输出都进入内存。不会抓取桌面、录音、播放声音或打开网络端口。

成功时进程返回 0，输出包含 `Playing`、`D3D11Memory`、`force_accepted=Some(true)`、`eos=true` 和 `final=Null`。视频至少有 20 个 RTP 帧末标记，音频至少 90 块包含非零数据，报文长度、RTP 版本、载荷类型和 PCM 块格式检查均通过。这里的阈值只判断探针是否工作。帧末标记不证明电视已解码，关键帧请求获接收也不证明已经产生 IDR。实际串流的成功标准仍在[设备回归](../../docs/android-tv-emulator.md)中。

# 首次运行

已有主机预览 ZIP 时，先完整解压到 Windows x64 本机，双击 `sofaLink.exe`。关闭窗口时主机留在系统托盘。电视客户端需单独安装。已配对状态保存在当前 Windows 用户目录，升级时可以换解压位置。详见[使用说明](../apps/host/QUICKSTART.txt)和[构建与验收](../apps/host/README.md)。连接未加密，仅在受控的可信局域网试用。

下列源码开发命令均在仓库根目录的 PowerShell 7 中运行。

## 无设备体验

安装 Rust stable 和 Visual Studio C++ Build Tools（含 Windows SDK），然后运行：

```powershell
cargo run --locked -p sofalink-tui
./scripts/check.ps1
```

Enter 开始或结束，D 查看详情，1–7 选择模拟场景，Q 退出。这个入口不安装驱动，不连接电视。它验证状态与异常恢复逻辑，不输出真实媒体性能结论。源码声明 Rust 1.88；当前开发环境已验证 Rust 1.96，首次构建建议使用当前 stable。

## 实际串流的前置条件

开发回归可以直接使用[无窗口 Android TV 套件](android-tv-emulator.md)，只需本机媒体环境和专用 AVD，可以跳过下文的实体电视授权、Steam 和局域网配置。

- Windows 主机和支持D3D11 与 NVENC的 NVIDIA GPU、已安装的显卡驱动。其他编码器与 GPU 尚未纳入当前验收范围。
- 媒体默认使用 Direct，启动主机无需 GStreamer 或 Python 运行时。首次使用可运行 `./scripts/rust-media.ps1 -Direct` 验证显卡。
- 完整模拟器测试仍使用 Python 调度、JDK 和 Android 工具。
- Fire TV / Android TV 与主机位于可信局域网，电视允许开发安装并已授权电脑的 ADB 连接。当前实机证据主要来自 Fire TV，不能推断所有 Android TV 型号均兼容。
- 构建 APK 需要 JDK 17、Android SDK Platform 35、Build Tools 36.0.0 和 NDK r27c。安装方法见 [Android TV 工程](../experiments/stream/client/README.md)。
- 如使用 Steam 入口，主机上的 Steam 已安装并登录。

当前协议不提供传输加密，运行前阅读 [安全边界](../SECURITY.md)。不要在路由器上开放这些端口到公网。

## 准备工具与客户端

```powershell
./experiments/stream/setup.ps1
./experiments/stream/check-client.ps1
./experiments/stream/build-client.ps1
# 如使用自定义 r27c 目录，可改用
# ./experiments/stream/build-client.ps1 -Ndk '<NDK目录>'
```

`setup.ps1` 将 JDK 17 和供串流脚本调用的 Platform Tools 下载到 `local/tools/`。使用 GStreamer 兼容后端或三后端基准时，请另运行 `./experiments/stream/setup.ps1 -GStreamer`。SDK、NDK 和模拟器由 Android SDK Manager 管理。首次 Gradle 构建会下载 Wrapper 指定的发行包和依赖。请遵守各组件条款。该脚本不会安装显卡或虚拟显示驱动。

构建产物为 `local/stream-build/streamlab.apk`，使用本地生成的调试签名。替换下方示例地址，并在电视上确认授权：

```powershell
$adb = Join-Path $PWD 'local/tools/platform-tools/adb.exe'
& $adb connect '192.168.1.50:5555'
& $adb -s '192.168.1.50:5555' install -r 'local/stream-build/streamlab.apk'
```

这套独立构建脚本不依赖 Android Studio。不要提交调试签名或将这些 APK 当作正式发行包。

## 电视发起 Steam 会话

启动脚本会在运行主机前构建并检查 Direct。

```powershell
./host.ps1
# 可选兼容模式为 -MediaBackend Rust 或 -MediaBackend Python
```

打开电视 sofaLink 应用，输入电脑局域网地址和主机控制台显示的配对码；随后从电视选择“开始游戏”。遥控器菜单中的“结束会话”请求停止和恢复。主机服务必须持续运行；Ctrl+C 触发清理。配对、异常恢复与现有限制见 [控制闭环](tv-host-control-2026-10-12.md)。

Windows 防火墙需允许可信局域网内必要的主机程序连接。控制默认 TCP 47990，媒体和反馈的端口及传输方式见 [串流说明](../experiments/stream/README.md)。请按实际使用范围配置，不要直接关闭防火墙。

## 设备开发诊断

复制公开示例，并把 `device` 改成自己的电视 IPv4 地址：

```powershell
Copy-Item config.example.json config.local.json
```

`config.local.json` 已被 Git 忽略，仅供开发脚本读取；它不是主机配对凭据文件。只需要独立媒体实验时，可直接使用准备好的工具：

```powershell
./experiments/stream/setup.ps1 -GStreamer
./experiments/stream/run.ps1 -Build -Install -Seconds 60
```

TUI 的 Fire TV 入口还固定从 `%LOCALAPPDATA%/Android/Sdk/platform-tools/adb.exe` 查找 ADB；仅执行 `setup.ps1` 不会准备这个路径。使用该入口前通过 Android SDK 安装 Platform Tools 到默认 SDK 目录，完成设备授权。

```powershell
# Direct 测试图与测试音
./start.ps1 -FireTv -TestSource
# 桌面与 Steam 诊断
./start.ps1 -FireTv -SteamBigPicture
```

模拟器安装与 AVD 创建另见 [模拟器指南](android-tv-emulator.md)。原生桌面虚拟屏入口需要额外驱动与管理员授权，见 [桌面说明](../apps/desktop/README.md)；目前不能按通用安装体验来使用。

## 提交反馈

提供提交 SHA、设备型号、版本、命令和脱敏日志片段。不要上传 `local/`、`config.local.json`、配对凭据、完整截图或签名密钥。贡献流程见 [CONTRIBUTING.md](../CONTRIBUTING.md)。

# sofaLink Android TV

在 Android Studio 打开本目录，Gradle JDK 选 17。仓库自带 Gradle 9.1.0 Wrapper，构建使用 [AGP 9.0.1](https://developer.android.com/build/releases/agp-9-0-0-release-notes)、[内置 Kotlin](https://developer.android.com/build/migrate-to-built-in-kotlin) 和 Kotlin/JVM 2.2.10。首次构建要联网下载 Gradle、插件及依赖。

播放端默认使用异步 MediaCodec、TCP 视频和 PCM 音频。Direct 可选 `udp-fec` 视频和 Opus 音频。Gradle 构建 APK 时会从 Cargo 缓存或 crates.io 获取并校验 libopus 源码，使用 NDK 编译。详见[传输参数与 4K60 回归](../../../docs/delivery.md)。

## 本机开发

在仓库根目录用 PowerShell 7 运行。脚本优先使用显式 `-Jdk`，然后是 `local/tools/jdk/` 下的 JDK，再使用环境中的 Java。

```powershell
# 仅 JVM 和 Python，无需 Android SDK
./scripts/test.ps1 -Suite Protocol

# 准备 Android SDK（已有 r27c 可省略最后一个包）
sdkmanager --install 'platforms;android-35' 'build-tools;36.0.0' 'ndk;27.2.12479018'
./experiments/stream/build-client.ps1
./experiments/stream/gradle.ps1 -Tasks ':app:lintDebug'

# 完整回归需要另行准备专用 AVD 与媒体环境
./scripts/test.ps1 -Suite All
```

SDK 使用 `ANDROID_HOME` 或 Windows 默认位置 `%LOCALAPPDATA%\Android\Sdk`。自动化 AVD 使用默认位置。NDK 优先使用脚本的 `-Ndk` 参数，其次是 `local/tools/ndk/android-ndk-r27c`，最后使用 SDK Manager 的 r27c。三个 ABI 都构建原生音频库。运行时仍可回退到 AudioTrack。

在本目录也可直接运行 `.\gradlew.bat -PjvmOnly :protocol:test` 或 `.\gradlew.bat :app:assembleDebug`。前者只配置 JVM 模块。后者生成 `app/build/outputs/apk/debug/app-debug.apk`，仓库构建脚本还会复制到 `local/stream-build/streamlab.apk`。已有 `local/stream-build/debug.keystore` 时沿用原调试签名，否则使用 Android 默认调试密钥。覆盖安装需要相同签名。不要提交密钥。

## 代码边界

- [ControlSession](protocol/src/main/kotlin/dev/livingroom/streamlab/ControlSession.kt) 生成界面状态和网络请求。命令带着渲染时的主机实例、会话、代次与连接版本，断线后丢弃旧命令。更改地址或端口须重新配对。
- [Playback](protocol/src/main/kotlin/dev/livingroom/streamlab/Playback.kt) 处理设备探测、启动和停止指令，区分播放意图、播放器运行状态与停止确认。会话规则和可用命令仍由 Rust 主机决定。
- [HostControl](app/src/main/kotlin/dev/livingroom/streamlab/HostControl.kt) 在 Android 主线程串行更新状态，把网络和能力查询交给后台线程。首页和播放器菜单使用同一套命令。Java 播放器保留 Surface、MediaCodec、输入和音频资源的生命周期，`native/Android.mk` 用 ndk-build 编译 C 音频库。
- [VideoQueue](protocol/src/main/java/dev/livingroom/streamlab/VideoQueue.java) 管理压缩帧的截止时间、容量和恢复点。[VideoDecoder](app/src/main/java/dev/livingroom/streamlab/VideoDecoder.java) 在专用线程上管理 MediaCodec、输入槽、呈现回调关联和停止流程。播放策略和基准用法见[异步解码与截止时间](../../../docs/decoder-deadlines.md)。
- [JVM 测试](protocol/src/test) 同时验证 Kotlin 控制行为和 Java 媒体算法。遥测样本写到 `protocol/build/fixtures`，Python 读取同一批字节。Android 使用系统 org.json，JVM 测试使用独立实现，APK 行为由[模拟器回归](../../../docs/android-tv-emulator.md)复核。

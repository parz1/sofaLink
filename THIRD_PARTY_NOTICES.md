# 第三方依赖与参考来源

本仓库自身代码与文档采用 [MIT](LICENSE)。MIT 不替代第三方组件的许可证，也不授予第三方商标、游戏素材或编解码专利权。本文件是来源索引，不是发行包完整的许可证清单。

## 构建与运行依赖

| 组件 | 使用位置与处理方式 |
| --- | --- |
| Rust crates | 依赖版本锁定在 `Cargo.lock`；以每个 crate 发布版本的许可证为准。可用 `cargo metadata --locked --format-version 1` 检查实际依赖和许可证字段。发行二进制前需要收集相应许可文本。 |
| [Rust 媒体主机](apps/media-host/README.md) | 独立 Cargo.lock 包括 gstreamer-rs、clap、ctrlc 和 windows-sys 等依赖。与探针复用同一套原生插件。 |
| [Rust Direct](docs/direct-media.md) | `windows`、`windows-core`、`libloading` 和 `nvidia-video-codec-sdk` 等依赖由媒体主机的 Cargo.lock 固定。仅从本机 NVIDIA 驱动加载 NVENC API，不捆绑驱动。分发前核对 [NVIDIA Video Codec SDK](https://developer.nvidia.com/video-codec-sdk) 与相关许可。 |
| [Rust 媒体探针](experiments/rust-media-probe/README.md) | 独立 Cargo.lock 锁定 gstreamer-rs、glib 及相关依赖。使用本地 GStreamer 原生插件，生成的导入库和 DLL 均不随源码分发。 |
| GStreamer 与 Python 发行包 | `experiments/stream/setup.ps1 -GStreamer` 下载到忽略的 `local/tools/`，Python 兼容后端通过 GI 调用，Rust 开发构建可直接加载其中的 DLL 和插件。不提交这些二进制。GStreamer 框架使用 LGPL，实际插件及其外部库需逐项核对；`gstreamer-plugins-restricted` 不能仅凭包名认定为同一许可证。参见 [GStreamer 官方许可说明](https://gstreamer.freedesktop.org/documentation/frequently-asked-questions/licensing.html)。 |
| Microsoft OpenJDK、Android SDK / NDK 与 Platform Tools | 本地构建、安装和测试工具；不作为 sofaLink 自有代码授权，也不随源码打包。以相应下载版本的许可和条款为准。 |
| [Gradle Wrapper 9.1.0](https://github.com/gradle/gradle/tree/v9.1.0/gradle/wrapper) | 仓库包含启动脚本和 Wrapper JAR，见 [Apache 2.0](experiments/stream/client/gradle/wrapper/LICENSE.txt) 与 [NOTICE](experiments/stream/client/gradle/wrapper/NOTICE)。发行包 SHA-256 由 Wrapper 配置固定。 |
| Android Gradle Plugin、Kotlin、JUnit、JSON-java | [Android TV 工程](experiments/stream/client/README.md)使用 AGP 9.0.1 和 Kotlin 2.2.10。Kotlin 标准库随 APK 打包。JUnit 4.13.2 仅供测试，JSON-java 20250517 仅在 JVM 端编译和测试时使用。 |
| Windows、NVIDIA 驱动与 Steam | 由使用者自行安装的运行环境；不随本仓库分发。 |
| 虚拟显示驱动、VDD Control 与 devcon | 桌面实验从 `local/game-space/vdd-control/` 读取外部二进制。本仓库没有提供下载、版本锁定或完整的上游许可记录；该依赖的来源、版本、校验值、许可和再分发条件仍需补齐。详见 [公开准备记录](docs/publication-readiness.md)。 |

## 参考实现

[Sunshine](https://github.com/LizardByte/Sunshine) 与 [Moonlight Android](https://github.com/moonlight-stream/moonlight-android) 用于媒体路径、性能与设备适配的公开资料对照；技术文档保留相关源码链接。现有 [串流说明](experiments/stream/README.md) 记录了 MediaTek 参数名的参考来源，并声明未复制 Moonlight 解码器实现。

这个声明不是对全部代码来源的独立审计。后续若引入上游代码、补丁、资源或片段，需要先核实其许可证兼容性，保留版权和许可文本，记录来源与版本；不能直接用本项目 MIT 覆盖。

## 发行包

公开源码与分发 APK / EXE / 驱动工具包是不同的检查范围。制作发行包时，应按实际包含的组件收集许可证和版权声明，确认 GStreamer 插件及外部库的义务、工具与驱动的再分发条件，以及所用编解码器的适用要求。当前不提供经过这些检查的整合发行包。

## libopus

Windows Direct 和 Android TV 原生音频模块均使用 opusic-sys 0.7.9 所附的 libopus。Rust 使用 opus 0.4.0 绑定，Android 通过 JNI 调用解码器。以下保留上游 COPYING。

```text
Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
                    Jean-Marc Valin, Timothy B. Terriberry,
                    CSIRO, Gregory Maxwell, Mark Borgerding,
                    Erik de Castro Lopo, Mozilla, Amazon

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of Internet Society, IETF or IETF Trust, nor the
names of specific contributors, may be used to endorse or promote
products derived from this software without specific prior written
permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

Opus is subject to the royalty-free patent licenses which are
specified at:

Xiph.Org Foundation:
https://datatracker.ietf.org/ipr/1524/

Microsoft Corporation:
https://datatracker.ietf.org/ipr/1914/

Broadcom Corporation:
https://datatracker.ietf.org/ipr/1526/
```

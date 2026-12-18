# 参与 sofaLink

欢迎用中文或英文提交问题和 Pull Request。项目处于实验阶段，当前重点是 Windows 主机、Android TV / Fire TV 客户端与 Steam 游戏会话闭环。环境准备见 [首次运行](docs/getting-started.md)，下一步工作见 [路线图](docs/roadmap.md)。

## 报告问题

请提供提交 SHA、Windows / Fire OS 版本、GPU、电视型号、启动命令、复现步骤、预期和实际结果。性能问题还需要注明分辨率、帧率、网络连接、采样时间和指标的测量边界。模拟器和实机结果请分开描述。

只上传复现所需的脱敏片段；隐藏配对码、凭据、设备地址、用户名、窗口标题和截图里的私人内容。安全漏洞请遵循 [SECURITY.md](SECURITY.md)。

## 版本与协作

- 先按[路线图](docs/roadmap.md)确认所属阶段。在 Issue 中写清一个可以复现或验收的行为。愿意认领时先说明将覆盖的设备和测试，避免重复工作。
- 维护者按复现条件、影响范围和修复风险分流。崩溃、退出后资源未恢复和凭据问题优先。安全问题单独走私密报告。用 GitHub Milestone 归集计划进入同一预览版的事项，合并前确认复现用例和更新说明。
- 目标分支以 GitHub 的默认分支为准。开发目录有未合并的成组改动时，在 PR 中说明依赖的基线。小改动不自行升版本，用户可见行为补充到 [CHANGELOG](CHANGELOG.md) 的未发布部分。
- 发布负责人按[版本流程](docs/releases.md)递增版本、核对配套包和审核发行说明。维护者先在干净检出核对构建与扫描，再切候选版本。签名材料和用户凭据不进入仓库。

## 修改与验证

日常开发从 `./scripts/test.ps1` 开始，统一运行下列 Rust、Kotlin、Java、Python 检查与 Windows 主机回环配对测试。改动客户端、会话或串流时再跑 `./scripts/test.ps1 -Suite All`，在专用 AVD 验证电视首页与实际音画恢复。环境要求和失败日志见[测试指南](docs/android-tv-emulator.md)。

改动 [Rust 媒体主机](apps/media-host/README.md)时，另跑 `cargo fmt --manifest-path apps/media-host/Cargo.toml -- --check` 和 `./scripts/rust-media.ps1 -Lint`。可用 `./scripts/test.ps1 -Suite Protocol -MediaBackend Rust` 做无原生 SDK 的交叉验证，有 AVD 与 NVENC 时再跑 `./scripts/test.ps1 -Suite All -MediaBackend Rust`。

[Direct 后端](docs/direct-media.md)可运行 `./scripts/rust-media.ps1 -Direct -Lint -BuildOnly` 做无 GPU 编译检查。使用 NVIDIA 设备时再运行 `./scripts/test.ps1 -Suite All -MediaBackend Direct`。三种媒体进程按相同参数对照时使用 `./scripts/benchmark-media.ps1`。

1. 从所要贡献的目标分支创建工作分支，尽量让一个 PR 只解决一个问题。
2. 保持 core 与设备 I/O、UI 分离，遵循 [目录和依赖方向](docs/monorepo.md)。状态变化必须有实际事件或明确的模拟事件作为依据。
3. 在 Windows PowerShell 7 中运行 `./scripts/check.ps1`，检查依赖边界、格式、Clippy、Rust 测试和全部模拟场景。
4. 修改客户端或反馈协议时，参考 [Android 工程](experiments/stream/client/README.md)安装 JDK 17 后运行 `./experiments/stream/check-client.ps1 -Jdk $env:JAVA_HOME`，再运行下方 Python 测试。未设置 JAVA_HOME 时脚本也支持 `local/tools/jdk/` 中的 JDK。

```powershell
$env:SOFALINK_TELEMETRY_FIXTURES = Join-Path $PWD 'experiments/stream/client/protocol/build/fixtures'
python -m unittest discover -s experiments/stream -p 'test_*.py' -v
```

Java 测试会生成 Python 交叉验证需要的协议包。只修改 Python 接收器时可以不设置该变量；跨语言用例会跳过，其他用例仍会运行。原生音频的设备测试入口是 `./experiments/stream/check-audio-native.ps1`，需要 NDK 和专用模拟器。

CI 检查 Rust、Kotlin / Java / Python 协议、Gradle APK 构建和 Linux 下的原生音频环形缓冲区，并扫描 Git 历史中的密钥。CI 不运行真实捕获、硬件编解码、驱动安装或电视会话；涉及这些行为的 PR 请写明实际验证设备、步骤、结果和未测部分。

## Pull Request

说明触发问题的条件、修改后的行为和验证结果。修复 bug 或修改协议时，补充能暴露该问题的回归用例。性能改进必须有相同条件下的测量依据。

不要提交 `config.local.json`、`local/`、日志、截图、工具包、驱动二进制或签名密钥。新文件提交前检查 `git status --short` 和暂存区内容。第三方代码必须有可核验的来源和许可证，并更新 [第三方说明](THIRD_PARTY_NOTICES.md)。

提交贡献表示你有权按本项目的 [MIT 许可证](LICENSE) 提供这些内容；已有第三方内容继续遵守各自的许可证。

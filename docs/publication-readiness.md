# 公开源码准备记录

## 开发者基线

本轮将 Windows 主机、独立媒体工程、Android TV 端、桌面包、测试和维护文件分组纳入版本控制。保留原有开发提交，合并目标为 `main`。下方的未跟踪文件数量是整理前的记录。当前范围为开发者源码，未发布签名安装包。

每次评审以待合并提交的 [GitHub Actions](https://github.com/parz1/sofaLink/actions/workflows/ci.yml) 为准。Windows 作业覆盖两套 Rust 工程、控制与协议测试、桌面更新逻辑、APK 构建与 Lint，Linux 作业覆盖原生音频缓冲、时钟漂移和 Git 历史扫描。首次检出可按[环境说明](getting-started.md)准备工具，运行 `./scripts/test.ps1`。有 GPU 的本地整包验收另见[版本流程](releases.md)。

## 2026-12-16 复核

已配置的 [parz1/sofaLink](https://github.com/parz1/sofaLink) 是公开仓库，默认分支为 `main`。此次检查时未发现 GitHub Release。本地开发分支的 HEAD 为 `5dcbb78`，比远端 main 多 6 个提交。工作区仍含两百多个未跟踪文件，涉及 Rust Direct、Gradle、WPF、测试和工作流。直接推送现有 HEAD 会遗漏它们。

1. 用 `python scripts/audit-source.py` 扫描所有本地可见 refs 和预期源码快照。脚本将已跟踪文件与未被忽略的新文件复制到临时目录，排除已删除文件，运行 Gitleaks、Actionlint、版本核对和两个 Cargo 清单检查。不修改暂存区。
2. 首批提交按可独立验证的范围整理。优先补全 workspace、独立媒体工作区与两个锁文件、Android Gradle 包装器和原生依赖，再整理主机、面板、文档和对应测试。包含删除和搬迁记录，逐项核对 `git status -uall`，不强制添加忽略文件。
3. 在干净检出运行 `python scripts/audit-source.py --require-clean` 和[构建与验证](../apps/host/README.md)。准备草稿 PR，标明所有依赖提交和未验证的真机条件。合并后再按[发布流程](releases.md)准备版本标签。
4. 首次检查未发现规则命中的凭据。仍需人工检查提交作者信息、设备记录、第三方代码和发行许可，确认远端 CI 通过。未改动远端分支、规则、标签或发布状态。

### 本地复现

已从不包含 `local/` 和编译缓存的源码快照，在两个临时目录分别构建 Windows x64 候选包与 Android TV debug APK。使用本机已安装的编译器和依赖缓存，Gradle 在 Android SDK 下安装了指定的 NDK。此验证不能代替全新系统或远端 CI 验收。

Windows 候选包还需检查程序中的本机路径。Rust 的错误位置可能包含构建用户的 Cargo 与 Rustup 路径。打包脚本对 Rust 与原生 libopus 分别映射路径，为发行用的 Direct 保留独立编译目录，再检查随包程序中是否仍包含用户目录或仓库根路径。

## 2026-11-01 历史记录

检查日期为 2026-11-01。定位：面向开发者的早期源码项目，尚无通用安装包。此记录覆盖当前工作区和本地可见 Git 历史，不代表远端默认分支已经包含这些文件。

## 本次补齐

- 根目录 MIT 许可证，版权署名为 GitHub 维护者 `parz1`；7 个 Rust 包继承统一许可证和仓库地址。
- README 的无设备快速开始、入口前置条件、项目阶段和文档导航。
- [首次运行](getting-started.md)、公开的 `config.example.json`，以及忽略本机配置、日志、APK 和密钥的规则。
- [贡献流程](../CONTRIBUTING.md)、[安全边界与私密报告说明](../SECURITY.md)、[第三方依赖与来源说明](../THIRD_PARTY_NOTICES.md)。
- GitHub Issue / PR 模板，以及只读权限、固定 Action 提交 SHA 的 CI。
- 客户端检查脚本支持显式 `-Jdk` 和 `JAVA_HOME`，无需预先在仓库本地安装整套 Android 工具链即可运行算法测试。

## 许可证选择

维护者选择 MIT：允许商业使用、修改与再分发，也允许下游闭源，前提是按许可证保留版权和许可声明；它不要求下游公开修改。适合希望降低使用与贡献门槛的当前项目。参见 [GitHub 的 MIT 说明](https://choosealicense.com/licenses/mit/)。

如将来更看重明确的贡献者专利授权，可评估 [Apache-2.0 第 3 条](https://www.apache.org/licenses/LICENSE-2.0)。MIT 的选择不覆盖第三方组件的许可义务；尤其不能直接把引入的 GPL 代码改标成 MIT，也不能用项目许可证替代驱动或编解码器的相应权利。

## 本地验证结果

| 检查 | 结果与范围 |
| --- | --- |
| `./scripts/check.ps1` | 依赖方向、格式、Clippy、Rust workspace 测试和 7 个模拟场景通过。当前 Rust 1.96。 |
| `./experiments/stream/check-client.ps1` | RTP、时钟、呈现与遥测 Java 检查通过；显式 `-Jdk` 入口也已验证。 |
| Python unittest | 4 项通过，包含使用 Java 生成协议包的跨语言接收验证，未跳过该用例。 |
| Gitleaks 8.30.1 | 本地全部可见 refs 的 7 个提交未命中；另对 Git 跟踪及未忽略的待提交文件导出快照扫描，未命中。扫描不包括被忽略的 `local/`、`target/` 或本机配置。 |
| 历史敏感路径检查 | 在本地可见历史中未找到 `config.local.json`、环境文件、签名密钥或私钥扩展名的提交记录。 |
| Actionlint 1.7.12 | 新增 workflow 校验通过。 |
| Cargo 元数据 | 7 个 workspace 包均声明 MIT 和正确的仓库地址。 |

Gitleaks 和 Actionlint 从官方版本发布页下载，并与上游发布的 SHA-256 清单核对。工具、扫描快照和测试产物均留在忽略的 `local/` 中。规则扫描无命中不等于完整的安全审计、代码来源审计或个人信息审计；提交作者信息及公开技术记录仍需维护者自行判断是否适合保留。

CI 将运行 Windows Rust、Kotlin / Java / Python 协议、Gradle APK 构建、Linux 原生音频环形缓冲区及全历史密钥扫描。当前只在本地验证了上表项目；GitHub 托管环境、Linux 原生测试和完整新电脑实机安装仍需实际执行。CI 不安装显示驱动、不连接电视，不替代游戏和设备验收。

## 同步到 GitHub 时

- 当前分支含有此前的媒体与桌面实验改动，以及新增但尚未跟踪的协议源码、测试与验收文档；提交前一并检查引用是否完整，不能只上传 README 或 workflow。
- 检查 `git status --short`、暂存区 diff 和 `git diff --cached --check`；不要强制添加被忽略的本机文件。
- 推送后确认 CI 在实际目标分支通过，再在 Settings / Rules 中将所需检查设为合并条件。本次没有修改远端分支或仓库规则。
- 在仓库设置中确认 Private vulnerability reporting、secret scanning / push protection 和依赖安全提醒的实际状态。`SECURITY.md` 本身不会启用这些功能。私密报告设置步骤见 [GitHub 官方说明](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/configure-for-a-repository)。

## 面向普通用户发行前

- 补齐外部虚拟显示驱动 / VDD Control / devcon 的上游来源、确定版本、校验值、许可文本与再分发条件；当前只能视为已有本机环境中的实验依赖。
- 按实际包含的组件生成第三方许可和版权清单，核对 GStreamer 插件及外部库；不能把本地工具目录直接压缩作为安装包。
- 完成原生手柄、固定游戏持续游玩与正常退出恢复的实机验收；为支持的设备、显卡、分辨率和音频模式给出明确范围。
- 在干净 Windows 环境走通准备、安装、配对、异常恢复和卸载流程；完善下载校验、签名、安装与升级路径，再发布正式 APK / EXE。

这些发行事项不阻止按当前实验定位公开源码，但 README 和下载页应持续保留相应边界。

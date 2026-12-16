<div align="center">
  <img src="public/app-icon.png" alt="ModVault" width="76" height="76" />
  <h1>ModVault</h1>
  <p><strong>专为 Windows 玩家打造的 Mod、汉化补丁与本地存档一体化桌面管理器</strong></p>
  <p>一键可逆开关不留残留 | 同盘硬链接零额外占用 | 后台自动备份存档 | WebDAV 跨设备同步</p>
  <p>
    <a href="https://github.com/reevebyte/modvault/releases"><img src="https://img.shields.io/github/v/release/reevebyte/modvault?style=flat-square&label=Release" alt="Release" /></a>
    <a href="https://github.com/reevebyte/modvault/releases"><img src="https://img.shields.io/github/downloads/reevebyte/modvault/total?style=flat-square&label=Downloads" alt="Downloads" /></a>
    <a href="https://github.com/reevebyte/modvault/stargazers"><img src="https://img.shields.io/github/stars/reevebyte/modvault?style=flat-square&label=Stars" alt="Stars" /></a>
    <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-262522?style=flat-square" alt="Windows 10/11" />
    <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%2B%20Rust-3a3733?style=flat-square" alt="Tauri v2 + Rust" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-2f855a?style=flat-square" alt="MIT License" /></a>
  </p>
  <p>
    <strong>简体中文</strong> | <a href="README_EN.md">English</a>
  </p>
  <p>
    <a href="#为什么用-modvault">为什么用 ModVault</a> |
    <a href="#界面预览">界面预览</a> |
    <a href="#核心功能">核心功能</a> |
    <a href="#下载与安装">下载与安装</a> |
    <a href="#常见问题">常见问题</a> |
    <a href="#本地开发">本地开发</a>
  </p>
</div>

<p align="center">
  <img src="docs/images/hero-patches-light.png" alt="ModVault 主界面预览" width="100%" />
</p>

---

## 为什么用 ModVault？

**ModVault** 基于 **Tauri v2 + React + Rust** 构建，专注解决单机与 Steam 玩家「补丁/汉化打完难清理、Mod 冲突难排查、大补丁占双倍硬盘、换设备存档接不上」的真实痛点，轻量顺滑且数据完全由你掌控。

| 传统手动折腾的痛点 | ModVault 的解法 |
| :--- | :--- |
| **打完汉化 / 补丁想还原，游戏目录早已混成一团** | 启用前自动备份即将覆盖的原版文件；禁用时严格按逆序还原，游戏目录一键恢复纯净。 |
| **几 GB 的材质包 / 完整补丁备份一份就占双倍硬盘** | 仓库与游戏同盘时，对 `>= 4 KB` 不可变资源采用**只读 NTFS 硬链接**，秒级切换且几乎不占额外空间。 |
| **`.exe` 安装程序类汉化 / DLC 补丁，传统管理器接管不了** | 内置**安装程序目录快照捕获**，自动追踪安装过程中新增与修改的文件，一键转化为可逆补丁。 |
| **玩到一半坏档、误删存档，或重装系统进度丢失** | 后台轻量监测游戏进程，支持运行中定时 + 退出自动去重快照；每次还原前自动保留安全回滚备份。 |
| **台式机、笔记本、Windows 掌机换着玩，存档和补丁不同步** | 内置 **WebDAV 网盘**（坚果云等）与本地同步盘支持，跨盘符 / 跨用户名自动适配路径。 |

---

## 界面预览

<p align="center">
  <strong>深色模式 — 存档自动识别、快照备份与安全回滚</strong><br />
  <img src="docs/images/saves-dark.png" alt="ModVault 存档管理深色模式" width="100%" />
</p>

<p align="center">
  <strong>存储治理 — 空间占比透视、仓库迁移与自动备份策略</strong><br />
  <img src="docs/images/settings-storage-light.png" alt="ModVault 存储空间治理" width="100%" />
</p>

<p align="center">
  <strong>跨设备同步 — WebDAV 与本地同步盘配置（深色模式）</strong><br />
  <img src="docs/images/settings-sync-dark.png" alt="ModVault WebDAV 跨设备同步" width="100%" />
</p>

---

## 核心功能

### 1. 统一游戏库与分组管理
- **Steam 多盘符扫描**：自动读取 `libraryfolders.vdf` 与 `appmanifest_*.acf`，跨盘扫描已安装 Steam 游戏与本地封面。
- **本地游戏支持**：支持手动添加非 Steam 游戏、自定义封面图、启动脚本（`.bat` / `.cmd`）及附加参数。
- **工作台与拖拽分组**：侧栏树形列表与海报墙视图双向联动，支持一键拖放游戏至自定义分组、快速重命名与独立运行状态监控。

### 2. 零残留 Mod / 补丁引擎
- **全格式接入**：支持直接拖入 `.zip` / `.7z` / `.rar` 压缩包、本地文件夹，以及通过 **安装程序目录快照捕获（`.exe`）** 将传统汉化/DLC 安装程序纳入可逆管理。
- **同盘 NTFS 硬链接 + 原版自动备份**：
  - 启用补丁时自动备份即将覆盖的原版文件；
  - 当仓库与游戏位于同一磁盘时，对 `>= 4 KB` 的不可变资源自动采用 **只读 NTFS 硬链接**，秒级切换且**不额外占用双份硬盘空间**，同时隔离 `.ini` / `.json` / `.cfg` 等可写配置文件；
  - 禁用或卸载前清理时严格按逆序还原原版文件与层级覆盖关系，保证游戏目录恢复纯净。
- **冲突检测与联机安全**：支持启用前文件冲突预览、子目录部署重定位、多线程 SHA-256 完整性校验，并在检测到 EasyAntiCheat / BattlEye 且已启用补丁时自动弹出联机安全提醒。

### 3. 本地与自动存档管理
- **多引擎路径识别**：自动扫描 Steam 云/本地存档、`AppData (Roaming / Local / LocalLow)`、Unity `app.info`、RPG Maker (`www/save`) 与「文档」目录，支持手动指定/忽略目录并自动隐藏冗余空壳目录。
- **无感自动备份**：后台轻量检测游戏进程，支持运行期间按分钟间隔定时备份与退出自动备份；生成快照前自动对比内容指纹去重并按保留上限滚动清理。
- **安全回滚与 `.sl2` 兼容**：每次还原或导入外部存档前都会在 `_pre_restore` 中保留现场安全备份（先完整校验再覆盖）；导入 `.sl2` 存档时支持自动重写目标 SteamID64 与 BND4 MD5 校验。

### 4. 跨设备同步与便携迁移包
- **WebDAV 网盘 & 同步盘目录**：支持直接配置坚果云等标准 WebDAV 服务或本地同步文件夹，在多台设备（台式机 / 笔记本 / 掌机）间同步存档快照、Mod/补丁包、启用顺序及删除墓碑；采用跨盘/跨用户可移植清单，自动适配不同盘符与用户路径。
- **`.mvpack` 单游戏迁移包**：支持一键将单款游戏的补丁、启用方案与历史存档导出为便携迁移包，在另一台电脑直接拖入即可导入并还原状态。

### 5. 存储空间治理与应用内更新
- **空间占用透视**：在「设置 → 存储」中直观展示补丁仓库、原版备份、存档快照、安全回滚备份、封面数据库与临时缓存占比，并提供跨盘硬链接迁移提醒。
- **一键去重与压缩**：支持「同盘硬链接去重」（迁移仓库后一键恢复空间共享）、「清理残留缓存并 `VACUUM` 压缩数据库」以及清理已卸载 Steam 游戏的残留归档。
- **签名自动更新**：内置基于 GitHub Releases 与公钥验签的应用内检查与一键升级。

---

## 下载与安装

1. 前往 [GitHub Releases](https://github.com/reevebyte/modvault/releases/latest) 下载最新版 `ModVault_<version>_x64-setup.exe` 安装包运行安装。
2. 安装后可在应用内 **设置 → 关于 → 检查更新** 接收后续签名更新。

---

## 架构与数据安全

ModVault 将**可跨设备同步的资产**与**本机状态库**清晰解耦：

| 目录 / 存储 | 用途说明 |
| :--- | :--- |
| `<数据目录>/modvault.db` | 本机 SQLite（WAL 模式），保存游戏索引、文件指纹、原始备份映射与设置 |
| `<仓库根目录>/patches/` | 按游戏和补丁 ID 隔离存放已入库补丁原件（可一键整库迁移至游戏所在磁盘） |
| `<仓库根目录>/originals/` | 首次覆盖游戏原生文件时提取的原版备份 |
| `<存档目录>/custom/` | ZIP 格式历史存档快照与还原前 `_pre_restore` 安全备份 |
| WebDAV 账号凭据 | 在 Windows 上使用系统 **DPAPI** 本机加密存储，绝不以明文落盘 |

---

## 常见问题

<details>
<summary>首次运行提示「Windows 已保护你的电脑」（SmartScreen）怎么办？</summary>

由于个人开源软件尚未使用商业 EV 代码签名证书，Windows SmartScreen 可能会弹出未知发布者提示。确认安装包下载自本仓库 [Releases](https://github.com/reevebyte/modvault/releases) 后，点击「更多信息 → 仍要运行」即可。后续应用内自动更新包均带有 Tauri 公私钥验签保护。

</details>

<details>
<summary>为什么建议把「Mod / 补丁仓库」放到和游戏同一个盘符？</summary>

同一 NTFS 分区下，ModVault 可以通过硬链接让游戏目录和仓库指向硬盘上的同一份文件数据块——即便几百 MB 或上 GB 的大补丁，启用后也不会在盘上占用双份空间。如果软件检测到仓库与大多数游戏不在同一盘符，会在「设置 → 存储」给出迁移引导，迁移后点一次「执行去重」即可共享已有大文件。

</details>

<details>
<summary>使用「安装程序 (.exe) 捕获」后，删除该 .exe 安装包会影响已入库的补丁吗？</summary>

不会。捕获完成后 ModVault 已将变更文件完整复制/链接到自身仓库并备份好原版文件，原有的 `.exe` 安装包可以随时删除。

</details>

---

## 技术栈

- **桌面壳与后端**：[Tauri v2](https://v2.tauri.app/) · Rust · SQLite (`rusqlite`) · `zip` / `sevenz-rust2` / `unrar` · `reqwest` (WebDAV)
- **前端界面**：React 19 · TypeScript · Zustand · Tailwind CSS v4 · shadcn/ui · DaisyUI v5 · Motion

---

## 本地开发

### 环境要求
- Windows 10 / 11
- Node.js 22+ 与 pnpm 11+
- Rust stable（含 Visual Studio C++ Build Tools）

### 常用命令

```powershell
# 安装前端依赖
pnpm install

# 启动开发环境（前端 Vite + Tauri 桌面窗口）
pnpm tauri dev

# 类型检查、UI 规范门禁与生产构建
pnpm typecheck
pnpm check:ui:strict
pnpm build

# 运行 Rust 后端全部单元测试
cargo test --manifest-path src-tauri/Cargo.toml

# 打包 Windows NSIS 安装程序
pnpm tauri build --bundles nsis
```

---

## 开源协议

基于 [MIT License](LICENSE) 开源。

如果 ModVault 帮到了你，欢迎点个 **Star** 支持项目持续更新，也欢迎在 [Issues](https://github.com/reevebyte/modvault/issues) 提交建议或反馈！
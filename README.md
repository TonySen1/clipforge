<h1 align="center">ClipForge</h1>

<p align="center">
  <a href="https://github.com/TonySen1/clipforge/stargazers"><img src="https://img.shields.io/github/stars/TonySen1/clipforge?style=flat&cacheSeconds=1800&label=Stars&color=cfffcf&labelColor=15181e" alt="Stars"></a>
  <a href="https://github.com/TonySen1/clipforge/pulls?q=is%3Amerged"><img src="https://img.shields.io/github/issues-search?query=repo%3ATonySen1%2Fclipforge%20is%3Apr%20is%3Amerged&style=flat&cacheSeconds=1800&label=Merged%20PRs&color=cfffcf&labelColor=15181e" alt="Merged PRs"></a>
  <a href="https://github.com/TonySen1/clipforge/network/members"><img src="https://img.shields.io/github/forks/TonySen1/clipforge?style=flat&cacheSeconds=1800&label=Forks&color=cfffcf&labelColor=15181e" alt="Forks"></a>
  <a href="https://github.com/TonySen1/clipforge/graphs/contributors"><img src="https://img.shields.io/github/contributors/TonySen1/clipforge?style=flat&cacheSeconds=1800&label=Contributors&color=cfffcf&labelColor=15181e" alt="Contributors"></a>
  <a href="https://github.com/TonySen1/clipforge/releases"><img src="https://img.shields.io/github/downloads/TonySen1/clipforge/total?style=flat&cacheSeconds=1800&label=Downloads&color=cfffcf&labelColor=15181e" alt="Downloads"></a>
</p>

<p align="center">一款轻量化、小而美的桌面视频剪辑工具。</p>

![ClipForge 空项目与视频导入界面](assets/clipforge.png)

![ClipForge 视频预览、媒体详情与剪辑时间线](assets/clipforge-editor.png)

## 技术栈

| 层 | 选型 |
|---|---|
| 语言 / 构建 | Rust 1.85+（edition 2021，`rust-toolchain.toml` 固定 stable） |
| GUI | egui / eframe 0.37，wgpu 后端 |
| 媒体处理 | FFmpeg sidecar CLI（`ffmpeg` + `ffprobe`），不链接 `ffmpeg-next` |
| 音频输出 | cpal 0.18 |
| i18n | rust-i18n 4.2（YAML 文案） |
| 系统主题 | dark-light 3 |
| 文件对话框 | rfd 0.18 |
| 配置目录 | directories 6 |
| 图标 / 打包 | 自研 `xtask`（resvg 栅格化、NSIS 安装包、zip 免安装包） |

## 特性

### 导入与预览

- **即拖即剪**：拖入视频或通过「打开方式」即可立即预览与编辑，关键帧索引和缩略图在后台异步生成。
- **流畅预览与精准定位**：支持带声播放、逐帧/按秒步进、预览区滚轮步进，以及点击时间码输入跳转；快进、拖标尺、跳切点或点章节均保持续播不中断。
- **预览画质切换**：在时间线右上角随时切换 `1/4`、`1/3`、`1/2`、`1:1` 预览倍率，流畅拖动的同时不影响导出画质。
- **原画截图**：一键将当前帧按源分辨率保存为 PNG / JPG（默认存回视频同目录，后缀与格式可在设置中修改）。
- **低占用解码**：后台独立线程解码配合 96 MB LRU 帧缓存，回看片段瞬时响应；长视频缩略图优先调用 NVIDIA 硬件解码并自动回退软件解码。

### 时间线编辑

- **常用剪辑与 200 步撤销**：支持分割、裁剪、复制/粘贴、一键创建副本、合并与删除，全部操作支持 200 步撤销/重做。
- **多选、框选与自动调序**：支持空白处拉框多选、`Ctrl` 点选与 `Shift` 范围选；多段可整体拖动，拖到其他片段上自动插入调序，支持批量复制与批量删除。
- **顺手的时间轴导航**：滚轮锚点缩放（可继续缩至适应比例的 `1/5` 留出片尾空白）、底部横向滚动条、中键拖动平移、`Shift+滚轮` 横移，拖红线或片段贴边自动滚屏。
- **吸附开关与一键清隙**：支持吸附到片段边缘、播放头、起点与帧网格，工具栏内置磁吸开关；右键空隙可「闭合此处空隙」或「清除全部空隙」，空隙处预览显示纯黑画布。
- **分组与跟随选中**：跨源合并自动编组并标注青色底线，支持右键取消分组、分割自动解绑；默认开启「指针自动选择当前片段」（设置可关），连续分割更顺手。
- **独立快捷键面板**：顶部工具栏「设置」旁设有键盘图标，集中查看并内联录制 14 项核心快捷键，支持冲突提示与一键恢复默认。
- **章节标记**：自动读取视频内嵌章节，支持 `C` 键打点、标尺拖动、行内重命名、按片段生成与一键复制 B 站 / YouTube 时间轴文本，导出自动写入容器。

### 导出

- **无损导出（流复制）**：`-c copy` 原画极速输出，剪切点吸附关键帧并在导出前明示实际入出点与漂移量。
- **多段无损拼接**：逐段按关键帧边界吸附并走原生容器临时段拼接，消除含 B 帧视频接缝卡顿；参数不一致时预检提示并一键切至精确导出。
- **精确导出与智能剪切**：精确到帧输出，默认开启「智能剪切」——兼容素材仅重编码剪切边界、中间画面直接复制，兼顾精准与速度；空隙自动补黑场与静音。
- **自定义 MP4 封面**：点击时间线左上角「设置封面」或右键截图按钮，用当前帧或本地 JPG / PNG 写入内嵌封面；纯换封面可走无损导出秒出片。
- **清晰可控的导出体验**：支持记住上次导出目录、实时进度条与已用时显示、随时取消，先写 `.part` 临时文件再原子改名防损坏。

<details>
<summary>导出编码与智能剪切技术说明</summary>

- 编码器随容器自动匹配：`mp4 / mov / mkv` 使用 H.264 CRF 18 + AAC 192k，`webm` 使用 VP9 + Opus。
- 智能剪切要求 H.264 / HEVC、8 位 YUV420P、无 B 帧、无旋转、关键帧索引完整且可复制段至少 2 秒；多段素材需编码、尺寸与帧率一致，WebM 走完整编码。
- 未指定封面时，MP4 导出会尝试保留首段素材内嵌的 JPEG / PNG 封面（其他容器不写入封面）。
- 导入各阶段耗时记录保存在本机 `%LOCALAPPDATA%\ClipForge\import-timing.log`（不含素材名称与路径）。

</details>

### 外观与更新

- **双语与主题**：内置简体中文 / English 实时切换，顶部按钮一键循环浅色 → 深色 → 跟随系统。
- **简洁桌面体验**：顶部标志与空白栏可拖动窗口、双击最大化；缺失 FFmpeg 时给出明确排查指引而非崩溃。
- **静默检查更新**：启动约 6 秒后检查 GitHub 新版，仅在状态栏轻提示；点击后后台下载安装包并校验大小与 SHA-256，确认后拉起安装向导。

## 使用

### 直接使用

从 [Releases](https://github.com/TonySen1/clipforge/releases) 下载，提供两种分发：

| 版本 | 文件 | 说明 |
|---|---|---|
| **完整版**（推荐） | `ClipForge-<version>-win64-setup.exe`<br>`clipforge-<version>-x86_64-pc-windows-msvc.zip` | 内置 FFmpeg（约 150 MB），装好即用 |
| **精简版** | `clipforge-<version>-x86_64-pc-windows-msvc-slim.zip` | 不含 FFmpeg（约 12 MB），需自备 |

- 安装版安装到当前用户目录，开始菜单快捷方式默认创建，桌面快捷方式可选
- 免安装版解压即用，删除目录即卸载

### FFmpeg

**发行包已内置 FFmpeg**，位于 `bin/`（`ffmpeg.exe`、`ffprobe.exe` 及它们依赖的 DLL），
下载后无需任何额外安装。许可与来源见 [`THIRD_PARTY.md`](THIRD_PARTY.md)。

如果更想用自己的构建（**FFmpeg 6.0+** 或较新的 git 版本），查找顺序是：

1. 偏好文件中的显式路径（目录或可执行文件均可）
2. `clipforge.exe` 同级目录的 `bin/`
3. 应用资源目录
4. 系统 `PATH`

精确导出需要 `libx264`（WebM 需要 `libvpx-vp9` 与 `libopus`）；缺失时程序会降级或明确报错。

### 基本流程

1. 拖入视频（或点「导入视频」）
2. 在时间线上拖动、裁剪或分割出需要的片段
3. 点「导出」，确认输出路径、容器与模式
4. 无损模式会显示吸附后的实际剪切点；跨片段且参数不一致时改用精确导出

### 快捷键

以下为默认键位，均可在主窗口右上角「快捷键」键盘图标面板中查看与自定义：

| 键 | 作用 |
|---|---|
| Space | 播放 / 暂停 |
| S | 在播放头处分割所选片段 |
| Ctrl+C / Ctrl+V | 复制所选片段（支持多选） / 顺延粘贴副本（可连按粘贴多个） |
| Ctrl+D | 一键创建所选片段副本（支持多选）并自动选中 |
| M | 与相邻片段合并（同源无缝还原为整段；跨源/非连续编为一组，可右键取消分组） |
| C | 在播放头处添加章节 |
| Delete / Backspace | 删除所选片段（支持多选批量删除） |
| Ctrl+Z / Ctrl+Shift+Z | 撤销 / 重做 |
| ← / → | 默认逐帧后退 / 前进，可在「设置 → 方向键步进 → 按秒跳转」输入 1–3600 秒 |
| Shift+← / → | 默认每次移动 1 秒，启用按秒跳转后改为逐帧移动 |
| ↑ / ↓（兼容 PageUp / PageDown） | 在全部片段的首尾切点与空隙边缘之间连续跳转 |
| Ctrl+E | 打开导出对话框 |
| 双击轨道区或反斜杠键（＼） | 时间线适应全部内容 |
| Esc | 取消正在进行的拖拽、框选或快捷键录制 |

**鼠标操作**

- **选择与移动**：空白处左键拉框多选，`Ctrl` 加减选、`Shift` 范围选；拖动片段主体移动（多选整体平移，拖到其他片段上自动插入调序），拖动左右边缘裁剪。
- **定位与导航**：点击或拖动标尺/播放头定位（放大后贴近左右边缘自动滚屏）；时间线滚轮锚点缩放，`Shift+滚轮` 或中键拖动水平平移，底部滚动条拖动定位总时间轴。
- **预览步进**：鼠标悬停在预览区滚动滚轮步进播放头（遵循方向键步进设置，按住 `Shift` 切换逐帧/按秒）。
- **快捷右键**：右键片段可复制/粘贴/创建副本/分割/取消分组/删除；右键空隙可一键闭合此处空隙或清除全部空隙。

设置页「导出」分组可开启 **导出时移除片段之间的空隙**：导出时自动跳过空白区间、不改动时间线排布。

### 偏好文件

```text
Windows: %APPDATA%\ClipForge\ClipForge\config\preferences.json
macOS:   ~/Library/Application Support/io.ClipForge.ClipForge/preferences.json
Linux:   ~/.config/clipforge/preferences.json
```

## 二次开发

### 环境

```bash
rustup show                     # 确认 stable 工具链
cargo run -p cf-app             # 开发运行，首次编译 eframe/wgpu 需要几分钟
```

### 工程结构

```text
crates/
  cf-core/     纯领域层：时间类型、错误、偏好、FFmpeg 封装、领域模型。不依赖任何 UI
  cf-ui/       设计系统：主题 tokens、i18n、可复用组件与弹窗。不启动进程、不改项目状态
  cf-app/      应用壳：窗口布局、状态机、worker 接线、二进制入口
assets/
  logo/        Logo 与图标 SVG 源
  icons/       由 xtask 生成的 PNG / ICO
  icons/ui/    界面图标源；`*-mask.png` 为现成品牌位图，栅格化时转单色剪影
  fonts/       HarmonyOS Sans SC 与许可
docs/          README 截图
locales/       en.yml / zh-CN.yml
xtask/         图标栅格化、检查与打包
tests/         测试素材与 ffprobe fixture
```

依赖方向严格单向：`cf-app → cf-ui → cf-core`。

### 常用命令

```bash
cargo test --workspace                       # 单元测试（不需要 FFmpeg）
cargo run -p xtask -- check                  # fmt + clippy(-D warnings) + test，CI 等价
cargo run -p xtask -- icons                  # 由 assets/logo/*.svg 重生成应用图标
cargo run -p xtask -- ui-icons               # 由 assets/icons/ui/* 重生成界面图标
cargo run -p xtask -- package                # release 构建 + 便携目录 + zip + 安装包
```

真实 FFmpeg 集成测试默认 `#[ignore]`：

```bash
cargo test -p cf-core --test export_integration -- --ignored
cargo test -p cf-core --test export_p6_integration -- --ignored
```

### 修改界面文案

所有用户可见文本走 `locales/*.yml`，代码里用 `tr("key")`。新增文案必须同时加进 `en.yml`
与 `zh-CN.yml`，否则 `crates/cf-ui/tests/i18n_consistency.rs` 会失败——它同时校验两套 key
完全一致、每个 `tr("...")` 字面量都有翻译。

### 修改颜色

所有颜色集中在 `crates/cf-ui/src/theme/tokens.rs`，UI 层不允许出现 `Color32::from_rgb` 等硬编码。
同一份 i18n 测试会扫描源码拦截违规。

### 打包

```bash
cargo run -p xtask -- package
```

产物在 `dist/`，一次生成完整版与精简版：

```text
clipforge-<version>-<target>/                 完整版便携目录（含 bin/ 里的 FFmpeg）
clipforge-<version>-<target>.zip              完整版免安装包
ClipForge-<version>-win64-setup.exe           安装包（完整版，需要 NSIS；缺失时跳过并提示）
clipforge-<version>-<target>-slim/            精简版便携目录（不含 FFmpeg）
clipforge-<version>-<target>-slim.zip         精简版免安装包
```

找不到 FFmpeg 构建时只产出精简版，并打印一条警告。

安装包由 `xtask` 生成 NSIS 脚本后调用 `makensis`，安装到 `%LOCALAPPDATA%\Programs\ClipForge`，
普通用户权限即可。安装目录和快捷方式在同一页设置，默认创建开始菜单快捷方式，桌面快捷方式可选。
升级时如果旧版仍在运行，先完成导出并保留需要的内容，再点「关闭 ClipForge 并继续安装」。
也可以手动退出后点「重试」。安装完成后，点击「启动 ClipForge」打开软件并退出向导，或点击「完成」直接退出向导。

构建安装包需安装 NSIS 3 和 Visual Studio 的 MSVC x86/x64 C++ 工具。向导插件按 NSIS 的 x86 架构编译，应用本身仍为 64 位。

完整版把 FFmpeg 复制到 `bin/`：打包脚本会从 `CLIPFORGE_FFMPEG_DIR`、`vendor/ffmpeg/bin`
或 `C:\tools\ffmpeg\bin` 里找一份构建，只复制 `ffmpeg.exe`、`ffprobe.exe` 与所需的
`av*.dll` / `sw*.dll`（不含 `ffplay` 与 `avdevice`）。许可与来源见 `THIRD_PARTY.md`。

想换一份 FFmpeg 构建时，设置 `CLIPFORGE_FFMPEG_DIR` 指向它的 `bin` 目录再打包即可。

## 已知限制

- 音频轨是视频轨的镜像显示，不渲染波形，也不能独立编辑
- **无损剪切只能落在关键帧上**；**无损拼接要求各段参数完全一致**，否则请用精确导出
- 容器时长可能比视频内容长约 130ms，这是 AAC initial padding 在流复制下的固有行为
- 精确导出的编码参数固定在 H.264 CRF 18 / preset medium / AAC 192k（webm 为 VP9 + Opus）
- 设置页没有 FFmpeg 路径输入框，只能通过偏好文件或 `PATH` 指定
- 打包脚本只生成当前平台产物；仅在 Windows 11 上做过端到端验收

## 许可

ClipForge 采用 GPL-3.0-or-later，见 `LICENSE`。第三方组件与 FFmpeg 分发说明见 `THIRD_PARTY.md`。

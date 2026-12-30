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

**导入与预览**

- 拖入视频或通过「打开方式」启动，读取基础信息后即可预览和编辑。关键帧索引和缩略图在后台生成，无损导出需等待索引完成。
- 预览播放带声音，音频作为主时钟；逐帧步进（快速 seek 与帧精确 seek 两种），鼠标悬停在预览画面上滚动滚轮即可步进（支持 `Shift` 切换逐帧/按秒）；播放中按秒快进/快退、点击/拖动标尺、输入时间码或点击章节跳转均保持续播；点击播放控制栏左侧时间码可直接输入时间（支持 `HH:MM:SS.mmm`、`MM:SS`、秒数及全角标点）精确跳转
- 在时间线右上角「缩放」左侧切换预览画质（1/4、1/3、1/2、1:1），不影响导出分辨率。
- **截图**：播放按钮旁的相机按钮把当前帧存成图片，始终按源视频原分辨率输出。
  默认存到视频同目录，命名为 `<原名><后缀>.png`（如 `Main Edit.mp4` → `Main Edit-poster.png`）；
  后缀与 PNG/JPG 在设置页可改，重名会自动加 `-2`、`-3`
- 解码在 worker 线程，UI 线程只上传纹理；内存帧缓存（96MB LRU）让回访区域瞬时命中

对于时长至少 30 秒、无需旋转且格式受支持的视频，后台缩略图优先使用 NVIDIA 硬件解码，失败后自动切换到软件解码。正常播放使用限线程软件解码。导入各阶段的耗时记录保存在本机 `%LOCALAPPDATA%\ClipForge\import-timing.log`，不含素材名称和路径。

**时间线编辑**

- 分割、复制/粘贴、一键创建副本（支持单段或多选批量连贴，右侧片段与章节自动顺延）、移动、裁剪左右边缘、合并、取消分组、右键「闭合此处空隙 / 清除全部空隙」、删除，全部可撤销/重做（200 步快照栈）；支持轨道空白区鼠标拉框多选、`Ctrl` 加减选与 `Shift` 范围选，多片段可整体拖动预览并在重叠时自动插入调序；默认开启「指针自动选择当前片段」（可在设置中关闭），移动播放头或按 `S` 分割后自动选中当前片段，支持连续分割
- 吸附到时间线起点、播放头、其他片段边缘与帧网格；拖动时显示参考线，Esc 取消；时间线工具栏内置磁吸开关按钮（开启蓝色高亮、可随时关闭并持久记忆）
- 自适应刻度、滚轮锚点缩放（可继续缩小至适应比例的 1/5 并在片尾留出空白操作区）、底部横向滚动条、中键拖动平移、Shift+滚轮水平滚动、拖动播放头/片段贴边自动滚屏、双击适应全项目
- 跨片段播放自动切换解码源；播放头停在空隙时预览区显示黑场
- **自定义快捷键**：主窗口顶部「设置」旁提供独立键盘图标入口，支持集中查看并内联录制 14 项核心快捷键（含冲突提示、即时保存与一键恢复默认）
- **章节标记**：导入时自动读取视频内嵌章节；按 `C` 键或在时间线播放头/标尺右键添加章节；标尺菱形标记支持悬停预览、单击跳转、拖动吸附与右键编辑；有章节时在「缩放」左侧显示章节下拉浮层，支持行内重命名、按片段生成与复制 B 站/YouTube 时间轴文本；导出时自动写入 MP4 / MOV / MKV / WebM 容器（适配裁剪区间、移除空隙与无损关键帧偏移）

**导出**

- **无损导出**：`-c copy` 流复制，不损失任何画质。剪切点会吸附到关键帧，导出前把实际入出点与漂移量显示给你
- **多段无损拼接**：逐段按关键帧边界吸附并使用匹配容器的原生临时段经 concat demuxer 合并，避免含 B 帧视频接缝卡顿；兼容性逐项预检，不一致时一键改用精确导出
- **精确导出与智能剪切**：精确模式默认开启智能剪切，显示预计复制比例、重编码时长或回退原因。兼容素材只重编码剪切边界，中间画面直接复制，音频单独编码。关闭开关或条件不满足时会完整重编码，空隙自动补黑场与静音。
- **自定义 MP4 封面**：点击时间线左上角「设置封面」，选择当前帧或 JPG / PNG 图片。也可右键点击截图按钮。点击缩略图可预览、更换或移除。只换封面时，导入完整 MP4 后选择无损导出即可，无需在片头插入静帧。
- 未指定封面时，MP4 导出会尝试保留首个导出片段的内嵌 JPEG / PNG 封面。其他输出格式不写入封面。Windows 资源管理器能否显示取决于缩略图处理程序和缓存。
- 智能剪切要求 H.264 或 HEVC、8 位 YUV420P、无 B 帧、无旋转、关键帧索引完整，且可复制部分至少 2 秒。多段素材的编码、尺寸、帧率需要一致。WebM 使用完整编码。
- 编码器跟随容器：mp4/mov/mkv → H.264 CRF 18 + AAC 192k，webm → VP9 + Opus
- 导出面板支持「记忆上次导出位置」（默认开启），下次导出自动定位到上次目录；关闭时默认存回源文件同目录
- 实时进度（流动条纹）、速度与剩余时间可读、随时取消、先写 `.part` 再原子改名

**其他**

- 简体中文 / English 双语，均即时生效并持久化
- **主题**：工具栏右侧一个按钮显示当前模式，点击在浅色 → 深色 → 跟随系统之间循环，即时生效并持久化
- **窗口操作** 可拖动顶部的 ClipForge 标志或工具栏空白区域移动窗口，双击可最大化或还原。
- 缺失 FFmpeg 时显示排查卡片而非崩溃；状态栏显示引擎版本、来源与许可
- **检查更新**：启动约 6 秒后静默检查，发现新版仅在状态栏提示。点击「有新版本」或「关于」中的「下载更新」后，
  后台下载 Windows 安装包，核对大小和 SHA-256 后打开安装向导。是否继续安装由用户决定。便携版也会打开安装向导。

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

鼠标：轨道空白处左键拖拽可拉框多选，`Ctrl` 点选加减选区，`Shift` 连续范围选；拖动片段主体移动（多选时整体平移，拖到其他片段上自动插入调序；片段两端自动吸附到相邻片段、播放头与时间线起点），拖左右边缘裁剪，点击或拖动标尺/播放头定位（放大后贴近左右边缘自动滚屏），右键空隙可一键闭合此处空隙或清除全部空隙。
预览区域滚轮上下/左右 = 步进播放头（遵循方向键步进设置，按住 `Shift` 切换逐帧/按秒）；
时间线区域滚轮上下 = 以鼠标为锚点缩放；Shift+滚轮 = 水平滚动；中键拖动平移；底部滚动条可拖动定位总时间轴。

设置页的「导出」分组可以开启 **导出时移除片段之间的空隙**：空白区间被跳过，片段直接相接，
时间线本身的排布不受影响。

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

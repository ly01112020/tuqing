# 图轻 Tuqing

**便捷图片压缩工具** · Windows / Linux / macOS

图轻在本地批量压缩 PNG、JPEG（.jpg / .jpeg）、WebP 和 SVG。默认保持格式和分辨率，支持 PNG、JPEG、WebP 互转和静态 SVG 导出位图。

## 下载与使用

从 [GitHub Releases](https://github.com/ly01112020/tuqing/releases) 下载 Windows x64 版，解压后双击 `tuqing.exe`。运行需要 [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/)。

Linux 和 macOS 可按下方说明从源码打包。Linux 解压后运行目录里的 `./tuqing`，macOS 解压后打开 `Tuqing.app`。这两个平台分别使用「添加图片」和「添加文件夹」按钮。

1. 拖入图片或文件夹，也可以使用顶部按钮。Windows 下点击「添加图片或文件夹」，按住 Ctrl 可混选，点击「添加所选」确认。
2. 选择输出格式与压缩模式，点击「开始压缩」或「开始转换」。默认包含子目录。桌面批量任务可暂停、继续或停止后续任务，当前图片会先完成。
3. 结果写入「已压缩」文件夹，保留目录层级。同名文件自动编号。同格式只保存更小的结果，跨格式转换成功后即使变大也会另存。
4. 点击「开始对比」，拖动滑块、按住空格查看原图、放大到 100% 或 200%，或切换预览底色。「显示差异」将白底上两个预览的像素差异放大 6 倍，便于定位变化。黑色表示该处预览相同。
5. 「返回目录」可回到添加页面，「查看记录」会重新显示本次会话的结果。「清空记录」只清除记录和临时预览，保留待压缩队列、原图和已保存文件。

## 格式转换与视觉优先 · v1.1.0

选择 PNG 或 WebP 可保留透明背景。JPEG 用白底合成透明区域，不支持像素无损。跨格式导出先按 EXIF 方向旋转像素，不复制原图的 EXIF 和 XMP。请保留原始文件。

为避免转换后偏色，缺少 ICC 或 sRGB 标记且具有特殊伽马或色度参数的 PNG 请保留原格式。暂不处理带有不支持的 HDR 参数的图片。

静态 SVG 按文档尺寸渲染，文字依赖本机字体。暂不转换含外部图片、滤镜、脚本或动画等内容的 SVG，复杂 CSS 和字体效果请对比确认。保持 SVG 格式时仅执行矢量优化。

桌面与局域网默认使用「视觉优先」。逐一回读候选文件，以不超过 512 × 512 像素的区块计算 SSIMULACRA2，取最低分，试验门槛为 90。检查透明度与局部误差，透明区分别在黑白底上评分。评分按 sRGB 数值估算，特殊色彩配置、不同设备或观看环境下仍可能看到差异。转换时的基准是已完成方向校正、渲染和必要铺底的位图。评分不是相似百分比，严格保留像素请选「像素无损」。

## 局域网服务 · v1.0.1

1. 在主机上勾选底部「局域网服务」，点击「复制地址」。应用会选用一个已连接的私有 IPv4 地址，优先使用 8787 端口。端口占用时请以界面显示的实际地址为准。
2. 同一局域网的电脑或手机在浏览器打开该地址。选择或拖入一张或多张图片，选择输出格式和模式，点击开始后才会上传。主机依次处理图片。
3. 点击「开始对比」预览效果，点击每张图的「下载」手动保存。体积未减小时会标明「下载试压图」。结果仅在当前网页中保留，刷新、关闭页面或清空记录前请先下载。
4. 取消勾选或退出桌面应用即可关闭服务，中途关闭会中断尚未完成的请求。

服务默认关闭。开启后使用明文 HTTP，能访问该地址的内网用户均可使用，无需登录。请仅在可信网络中开启。网页上传的图片在主机内存中处理，应用不会将其写到本机目录，也不提供浏览主机文件的入口。

## 压缩模式

| 模式 | 适用场景 |
| --- | --- |
| 视觉优先 | PNG 无损优化与多种量化策略竞争，JPEG 搜索质量与色度采样，WebP 比较无损、近无损及有损编码。耗时较长，默认同格式未找到更小的合格结果时保留原图 |
| 智能压缩 | PNG 尝试无损调色板或预测编码，JPEG 优先保留完整色度，WebP 视结果尝试无损编码 |
| 小体积 | PNG 优先调色板量化，渐变图可能改用真彩编码。JPEG 和 WebP 使用较低的编码画质 |
| 像素无损 | 输出 PNG 或 WebP，验证解码后的像素一致，可能去除附加元数据 |

单张文件最大 128 MiB，位图最多 3200 万像素。APNG、动态 WebP 和 16 位通道 PNG 暂不支持。遇到体积未减小的位图，可以预览或切换模式重试。

### SVG 矢量优化 · v1.0.2

桌面端、局域网网页和命令行均支持 UTF-8 编码的 SVG。保持原格式时各模式对 SVG 使用相同的清理规则，支持与位图混合处理。

- 根据文件内的引用清理闲置的 `id`、`name`、`data-name`、类名、空样式、无匹配项的 CSS 规则，以及 `defs` 中未使用的渐变、裁剪和滤镜等定义。保留图形的路径数据、视口、文本及有效样式。
- 遇到复杂样式或动态引用时保守处理。带脚本、事件处理器或自定义 XML 实体的文件会跳过。
- 若宿主网页的 CSS 或脚本依赖 SVG 内部的标识，请先检查压缩结果。图轻只能识别文件内部的引用。

## 一键打包

安装稳定版 Rust 和下表中的系统依赖，在目标系统的项目根目录运行对应脚本。Windows 和 macOS 也可以双击脚本。每次只构建当前平台的 Release 包，使用 `Cargo.lock` 锁定依赖，版本号取自 `Cargo.toml`。

| 系统 | 命令 | 构建环境 | 输出文件 |
| --- | --- | --- | --- |
| Windows x64 | `.\package-windows.cmd` | rustup、MSVC、Windows SDK、系统自带的 tar.exe | `tuqing-v<版本>-windows-x64.zip` |
| Linux GNU | `sh package-linux.sh` | C 编译器、pkg-config、GTK 3、WebKitGTK 4.1 开发包、tar 和 gzip | `tuqing-v<版本>-linux-<架构>.tar.gz` |
| macOS | `sh package-macos.command` | Xcode Command Line Tools | `tuqing-v<版本>-macos-<架构>.zip` |

输出目录默认为 `dist/`，可用环境变量 `TUQING_DIST_DIR` 指定其他目录。成功后会替换同名包。Linux 和 macOS 按 Rust 主机架构生成 `x64` 或 `arm64` 包。每个包都包含 README 和许可文件。

- Windows 首次使用时运行 `rustup toolchain install stable-x86_64-pc-windows-msvc`，并在 Visual Studio 生成工具中安装「使用 C++ 的桌面开发」。
- Linux 包动态依赖系统的 GTK 3 和 WebKitGTK 4.1。建议在计划支持的最旧发行版上打包。文件选择和系统提示使用桌面门户及 Zenity，打开输出目录使用 `xdg-open`。以 Ubuntu 24.04 为例，可运行以下命令安装依赖。

  ```sh
  sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev libwayland-dev xdg-desktop-portal zenity xdg-utils
  ```

- macOS 包含本地临时签名的 `Tuqing.app`，未使用 Developer ID 签名或公证。分发给其他电脑时，系统可能限制打开。

## 手动构建与命令行

以 Windows 为例，运行测试并单独构建可执行文件。

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc test --locked --release
$env:CFLAGS_x86_64_pc_windows_msvc = '/MT'
cargo +stable-x86_64-pc-windows-msvc rustc --locked --release --bin tuqing -- -C target-feature=+crt-static
```

程序位于 `target/release/tuqing.exe`。也支持命令行批处理。

```powershell
& '.\target\release\tuqing.exe' --batch '.\covers' | Out-Null
```

命令行保留原有的智能压缩默认值。可指定 `--visual`、`--compact` 或 `--lossless`。用 `--to png`、`--to jpg`、`--to webp` 统一指定输出格式。

```powershell
& '.\tuqing.exe' --batch --visual --to webp '.\covers' | Out-Null
```

使用本地样本对比智能压缩和视觉优先模式。此测试只读指定目录第一层的 PNG、JPEG 和 WebP，显示输入及输出字节数、编码耗时和最低分。

```powershell
$env:TUQING_BENCH_DIR = 'D:\images'
cargo +stable-x86_64-pc-windows-msvc test --release --locked compare_modes -- --ignored --nocapture
```

## 许可

新增图像处理组件的许可说明见 [codec-NOTICES](codec-NOTICES)。

图轻以 [GPL-3.0-or-later](LICENSE) 开源。依赖 libimagequant 的版权声明见 [imagequant-COPYRIGHT](imagequant-COPYRIGHT)。

WebP 编码使用 libwebp，版权和授权说明见 [libwebp-COPYING](libwebp-COPYING) 和 [libwebp-PATENTS](libwebp-PATENTS)。

This software is based in part on the work of the Independent JPEG Group.

### Claude 抓取与使用声明

本项目明确拒绝 Anthropic 及其代理通过 `ClaudeBot`、`Claude-SearchBot`、`Claude-User` 或其他方式为 Claude 抓取、收集或索引本仓库的内容，也反对将代码、文档和图像用于 Claude 的训练、微调、评测、检索或回答生成。

对本仓库中未另行授权且依法需要权利人许可的原创内容，未经权利人事先书面许可，禁止上述抓取和使用。对 GPL 或其他许可证已授予的权利，本声明仅表达项目意愿，不附加限制。

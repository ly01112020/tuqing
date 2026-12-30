# 图轻 Tuqing

**便捷图片压缩工具** · Windows / Linux / macOS

图轻在本地批量压缩 PNG、JPEG（.jpg / .jpeg / .jfif）、WebP、HEIC、HEIF、AVIF 和 SVG。默认保持格式和分辨率，支持上述六种位图格式互转和静态 SVG 导出位图。

## 下载与使用

从 [GitHub Releases](https://github.com/ly01112020/tuqing/releases) 下载 Windows x64 版，解压后双击 `tuqing.exe`。运行需要 [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/)。

Linux 和 macOS 可按下方说明从源码打包。Linux 解压后运行目录里的 `./tuqing`，macOS 解压后打开 `Tuqing.app`。这两个平台分别使用「添加图片」和「添加文件夹」按钮。

1. 拖入图片或文件夹，也可以使用顶部按钮。Windows 下点击「添加图片或文件夹」，按住 Ctrl 可混选，点击「添加所选」确认。
2. 选择输出格式与压缩模式，点击「开始压缩」或「开始转换」。默认包含子目录。桌面批量任务可暂停、继续或停止后续任务，当前图片会先完成。
3. 结果写入「已压缩」文件夹，保留目录层级。同名文件自动编号。同格式只保存更小的结果，跨格式转换成功后即使变大也会另存。
4. 点击「开始对比」，拖动滑块、按住空格查看原图、放大到 100% 或 200%，或切换预览底色。「显示差异」将白底上两个预览的像素差异放大 6 倍，便于定位变化。黑色表示该处预览相同。
5. 「返回目录」可回到添加页面，「查看记录」会重新显示本次会话的结果。「清空记录」只清除当前记录，保留待压缩队列、原图和已保存文件。

## 智能选择格式 · v1.4.0

输出格式默认仍为「保持原格式」，压缩模式默认「均衡压缩」。批量处理网站封面时可改选「智能选择格式」，点击「智能压缩」。

- 每张位图独立比较原图、同格式优化、WebP 和 AVIF。所有方案都基于同一原图，采用所选档位的质量要求。只保存通过校验且小于原图的最小候选，大小相同时优先保留原格式。没有更小的合格结果时保留原件，桌面端不会写出副本。
- 自动选择不改变显示尺寸，不给透明图铺底，SVG 保持矢量。若网站不接受 HEIC 等原格式，请直接指定网站支持的格式。指定转换会另存文件，结果可能变大。
- 智能选择需要更多编码时间，特别是高分辨率照片。对细小文字、渐变敏感时可搭配「高清压缩」。要求解码像素完全一致时选「像素无损」。智能选择会保留 JPEG 原图参与比较，跳过 JPEG 重编码。
- AVIF 对透明图分开编码颜色和透明度，复用无损透明通道。对 4:2:0 和 4:4:4 分别搜索质量，回读候选验证。WebP 在有损编码的局部误差过大时，可尝试只对 RGB 量化并无损编码，透明度仍须逐像素一致。

### Windows 体积与安装包

已发布的 v1.4.0 Windows x64 可执行文件为 15.74 MiB，便携 ZIP 为 6.42 MiB。当前源码构建启用新的体积优化后，可执行文件约 10.99 MiB，便携 ZIP 约 4.63 MiB，较原构建分别减少约 30% 和 28%。

EXE 仍包含 PNG、JPEG、WebP、HEIC、HEIF、AVIF、SVG 和桌面界面，并静态链接编解码器，因此解压后不用另装这些库。Release 构建使用跨依赖链接时优化和面向体积的编译选项；高频画质评分与 WebP 编码仍使用优化编译。构建保留错误恢复所需的展开信息，以免单张图片异常终止整个批处理。

Windows 可选生成 LZMA 压缩安装程序。当前源码构建的安装文件约 5.27 MiB；安装后应用约 10.99 MiB。安装程序会检查 WebView2 Runtime；若缺少，会询问是否安装。选择安装会启动微软 Evergreen Bootstrapper 并联网获取 Runtime；选择否会取消图轻安装。安装后会在当前用户的开始菜单创建快捷方式，也可以通过 Windows“已安装的应用”卸载。

## 手机照片与 AVIF · v1.3.0

- 将手机照片和设计稿一起拖入，选择「保持原格式」批量压缩。选择 AVIF 可统一导出网站封面，使用前请确认网站支持上传和展示 AVIF。
- HEIC 和 HEIF 输出均为 HEVC 编码的静态 HEIF 文件，区别在于文件后缀和下载类型。AVIF 使用 AV1。程序内置编解码器，无需安装系统扩展。
- 读取容器中的裁剪、旋转和镜像信息。保留支持的 RGB ICC 配置，其他支持的色彩空间转为 sRGB。按 8 位静态主图处理，重新编码时不保留 EXIF、XMP、景深或 HDR 增益图。高位深输入请使用有损档位，像素无损会跳过。多张独立照片和动画序列会跳过，避免丢帧。
- 透明素材导出为 HEIC、HEIF 时使用像素无损编码，可能较大。请保留原件。桌面端和局域网网页可在缺少原生解码支持时使用 PNG 预览，下载仍为所选格式。

## 压缩与格式转换

选择 PNG、WebP、HEIC、HEIF 或 AVIF 可保留透明背景。JPEG 用白底合成透明区域，不支持像素无损。跨格式导出会校正显示方向，不复制原图的 EXIF 和 XMP。请保留原始文件。

为避免转换后偏色，缺少 ICC 或 sRGB 标记且具有特殊伽马或色度参数的 PNG 请保留原格式。暂不处理带有不支持的 HDR 参数的图片。

静态 SVG 按文档尺寸渲染，文字依赖本机字体。暂不转换含外部图片、滤镜、脚本或动画等内容的 SVG，复杂 CSS 和字体效果请对比确认。保持 SVG 格式时仅执行矢量优化。

桌面、局域网和命令行都默认使用**均衡压缩**，保留原格式和原尺寸。批量制作网站封面时，如果上传系统接受 WebP，可选择「WebP + 均衡压缩」。文字很小或需要放大查看的封面可改用「高清压缩」。

所有档位都自动选择编码方案。PNG 比较无损优化、真彩预测和调色板，JPEG 搜索质量和色度采样，WebP 评估无损、近无损及有损编码。像素无损只使用可逐像素验证的方案。同格式没有更小的合格结果就保留原图。显式跨格式转换会另存，包括体积变大的情况。

有损候选按最大 512 × 512 像素分块回读，取最低 SSIMULACRA2 评分，并检查局部误差和透明度。透明区域分别在黑白底上评分。转换时以完成方向校正、渲染和必要铺底的图像为基准。评分按 sRGB 数值估算，无法保证每张图在所有设备上都看不出变化。有严格像素一致性要求时请选择「像素无损」。

桌面和命令行不设产品级像素数、文件体积或输出边长上限，也不自动缩放。实际可处理尺寸取决于可用内存和编码器，例如 WebP 单边最多 16383 像素。超过格式上限时会提示更换格式。

## 局域网服务 · v1.0.1

1. 在主机上勾选底部「局域网服务」，点击「复制地址」。应用会选用一个已连接的私有 IPv4 地址，优先使用 8787 端口。端口占用时请以界面显示的实际地址为准。
2. 同一局域网的电脑或手机在浏览器打开该地址。选择或拖入一张或多张图片，选择输出格式和模式，点击开始后才会上传。主机依次处理图片。
3. 点击「开始对比」预览效果，点击每张图的「下载」手动保存。同格式未减小时可下载原图。结果仅在当前网页中保留，刷新、关闭页面或清空记录前请先下载。
4. 取消勾选或退出桌面应用即可关闭服务，中途关闭会中断尚未完成的请求。

服务默认关闭。开启后使用明文 HTTP，能访问该地址的内网用户均可使用，无需登录。请仅在可信网络中开启。网页上传的图片在主机内存中处理，应用不会将其写到本机目录，也不提供浏览主机文件的入口。

## 压缩模式

| 模式 | 适用场景 |
| --- | --- |
| 高清压缩 | 海报、细小文字、需要放大查看的封面。分块最低评分要求 90 |
| 均衡压缩（默认） | 网站封面、文章配图，兼顾清晰度和流量。分块最低评分要求 82 |
| 极致压缩 | 列表缩略图等体积优先的场景，可能看到细节变化。分块最低评分要求 72 |
| 像素无损 | 支持 PNG、WebP、HEIC、HEIF、AVIF 的 8 位像素校验，可能去除附加元数据。保持 JPEG 格式时跳过 |

局域网上传保留单张 128 MiB 和解码 3200 万像素的输入保护。更大的文件请在桌面端打开。APNG、动态 WebP 和 16 位通道 PNG 暂不支持。手机实况照片、附带视频或 HDR 数据的 JPEG 请保留原件，导出的静态图可能丢失这些附加内容。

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
- Windows 需要安装包时，安装 NSIS 3 并确保系统提供 `curl.exe`，运行 `.\package-windows.cmd --installer`，一次生成便携 ZIP 和 `tuqing-v<版本>-windows-x64-setup.exe`。打包时会从微软官方地址下载 Evergreen Bootstrapper 并嵌入安装包；已下载的文件会缓存在 Cargo 目标目录，供后续打包复用。安装时若检测不到 WebView2 Runtime，会询问是否联网安装，选择否会取消图轻安装。也可通过环境变量 `MAKENSIS` 指定 `makensis.exe` 的完整路径。程序安装到当前用户的 `%LOCALAPPDATA%\Programs\Tuqing`，添加开始菜单快捷方式，可在 Windows 的“已安装的应用”中卸载。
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

默认 `--balanced`，也可选 `--high`、`--extreme` 或 `--lossless`。旧参数 `--visual` 和 `--compact` 分别对应高清和极致。用 `--to smart` 智能选择格式。用 `--to` 统一指定输出格式，可选 `png`、`jpg`、`webp`、`heic`、`heif` 或 `avif`。

```powershell
& '.\tuqing.exe' --batch --balanced --to smart '.\covers' | Out-Null
& '.\tuqing.exe' --batch --balanced --to avif '.\covers' | Out-Null
& '.\tuqing.exe' --batch --to webp '.\手机相册' | Out-Null
```

使用本地样本对比高清、均衡和极致压缩。此测试只读指定目录第一层支持的静态位图，显示输入及输出字节数、编码耗时和最低分。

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

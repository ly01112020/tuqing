# 图轻 Tuqing

**便捷图片压缩工具** · Windows x64

图轻在本地批量压缩 PNG、JPEG（.jpg / .jpeg）、WebP 和 SVG。位图保留原格式和分辨率，SVG 保留矢量图形。压缩完成后可以用滑块对比原图和结果。

## 下载与使用

从 [GitHub Releases](https://github.com/ly01112020/tuqing/releases) 下载 Windows x64 版，解压后双击 `tuqing.exe`。运行需要 [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/)。

1. 点击「添加图片或文件夹」，在 Windows 系统窗口中选中图片或文件夹，点击「添加所选」。按住 Ctrl 可混选，也可以直接拖入图轻。
2. 确认待压缩队列和压缩模式，点击「开始压缩」。默认包含子目录。
3. 结果写入「已压缩」文件夹，保留目录层级。同名文件自动编号。
4. 点击「开始对比」，拖动滑块查看压缩差异。支持按住空格查看原图、放大到 100% 或 200%，以及切换预览底色。
5. 「返回目录」可回到添加页面，「查看记录」会重新显示本次会话的结果。「清空记录」只清除记录和临时预览，保留待压缩队列、原图和已保存文件。

## 局域网服务 · v1.0.1

1. 在主机上勾选底部「局域网服务」，点击「复制地址」。应用会选用一个已连接的私有 IPv4 地址，优先使用 8787 端口。端口占用时请以界面显示的实际地址为准。
2. 同一局域网的电脑或手机在浏览器打开该地址。选择或拖入一张或多张图片，选择模式，点击「开始压缩」后才会上传。主机依次处理图片。
3. 点击「开始对比」预览效果，点击每张图的「下载」手动保存。体积未减小时会标明「下载试压图」。结果仅在当前网页中保留，刷新、关闭页面或清空记录前请先下载。
4. 取消勾选或退出桌面应用即可关闭服务，中途关闭会中断尚未完成的请求。

服务默认关闭。开启后使用明文 HTTP，能访问该地址的内网用户均可使用，无需登录。请仅在可信网络中开启。网页上传的图片在主机内存中处理，应用不会将其写到本机目录，也不提供浏览主机文件的入口。

## 压缩模式

| 模式 | 适用场景 |
| --- | --- |
| 智能压缩 | PNG 尝试无损调色板或预测编码，JPEG 优先保留完整色度，WebP 视结果尝试无损编码 |
| 小体积 | PNG 优先调色板量化，渐变图可能改用真彩编码。JPEG 和 WebP 使用较低的编码画质 |
| 像素无损 | 支持 PNG 和 WebP，验证解码后的像素一致，可能去除附加元数据。JPEG 可使用前两种模式 |

单张文件最大 128 MiB，位图最多 3200 万像素。APNG、动态 WebP 和 16 位通道 PNG 暂不支持。遇到体积未减小的位图，可以预览或切换模式重试。

### SVG 矢量优化 · v1.0.2

桌面端、局域网网页和命令行均支持 UTF-8 编码的 SVG。三个模式对 SVG 使用相同的清理规则，支持与位图混合处理。

- 根据文件内的引用清理闲置的 `id`、`name`、`data-name`、类名、空样式、无匹配项的 CSS 规则，以及 `defs` 中未使用的渐变、裁剪和滤镜等定义。保留图形的路径数据、视口、文本及有效样式。
- 遇到复杂样式或动态引用时保守处理。带脚本、事件处理器或自定义 XML 实体的文件会跳过。
- 若宿主网页的 CSS 或脚本依赖 SVG 内部的标识，请先检查压缩结果。图轻只能识别文件内部的引用。

## 从源码构建

需要 Rust MSVC 工具链、Visual C++ 构建工具和 Windows SDK。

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

指定 `--batch --compact` 使用小体积模式，指定 `--batch --lossless` 使用像素无损模式。

## 许可

图轻以 [GPL-3.0-or-later](LICENSE) 开源。依赖 libimagequant 的版权声明见 [imagequant-COPYRIGHT](imagequant-COPYRIGHT)。

WebP 编码使用 libwebp，版权和授权说明见 [libwebp-COPYING](libwebp-COPYING) 和 [libwebp-PATENTS](libwebp-PATENTS)。

This software is based in part on the work of the Independent JPEG Group.

### Claude 抓取与使用声明

本项目明确拒绝 Anthropic 及其代理通过 `ClaudeBot`、`Claude-SearchBot`、`Claude-User` 或其他方式为 Claude 抓取、收集或索引本仓库的内容，也反对将代码、文档和图像用于 Claude 的训练、微调、评测、检索或回答生成。

对本仓库中未另行授权且依法需要权利人许可的原创内容，未经权利人事先书面许可，禁止上述抓取和使用。对 GPL 或其他许可证已授予的权利，本声明仅表达项目意愿，不附加限制。

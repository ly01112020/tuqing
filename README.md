# 图轻 Tuqing

**便捷图片压缩工具** · Windows x64

图轻在本地批量压缩 PNG、JPEG（.jpg / .jpeg）和 WebP，保留原格式和分辨率。压缩完成后可以用滑块对比原图和结果。

## 下载与使用

从 [GitHub Releases](https://github.com/ly01112020/tuqing/releases) 下载 Windows x64 版，解压后双击 `tuqing.exe`。运行需要 [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/)。

1. 选择一张或多张图片，也可以选择整个文件夹或把文件拖入窗口。支持混合选择不同格式。
2. 默认包含子目录。批量结果写入所选文件夹下的「已压缩」，保留目录层级。同名文件自动编号。
3. 点击「开始对比」，拖动滑块查看压缩差异。支持按住空格查看原图、放大到 100% 或 200%，以及切换预览底色。

| 模式 | 适用场景 |
| --- | --- |
| 智能压缩 | 平衡画质和体积，PNG 以减小 60% 为目标，实际比例随图片而变 |
| 小体积 | PNG 使用调色板量化，JPEG 和 WebP 使用较低的编码画质 |
| 像素无损 | 支持 PNG 和 WebP，验证解码后的像素一致，可能去除附加元数据。JPEG 可使用前两种模式 |

支持单张最大 128 MiB、3200 万像素的静态图片。APNG、动态 WebP 和 16 位通道 PNG 暂不支持。遇到体积未减小的结果，可以预览或切换模式重试。

## 从源码构建

需要 Rust MSVC 工具链、Visual C++ 构建工具和 Windows SDK。

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc test --locked --release
cargo +stable-x86_64-pc-windows-msvc rustc --locked --release --bin tuqing -- -C target-feature=+crt-static
```

程序位于 `target/release/tuqing.exe`。也支持命令行批处理。

```powershell
& '.\target\release\tuqing.exe' --batch '.\covers' | Out-Null
```

指定 `--batch --compact` 使用小体积模式，指定 `--batch --lossless` 使用像素无损模式。

## 许可

图轻以 [GPL-3.0-or-later](LICENSE) 开源。依赖 libimagequant 的版权声明见 [imagequant-COPYRIGHT](imagequant-COPYRIGHT)。

This software is based in part on the work of the Independent JPEG Group.

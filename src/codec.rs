use anyhow::{Result, ensure};
use flate2 as _; // Use zlib-rs for the PNG encoder.
use imagequant::RGBA;
use png::{BitDepth, ColorType, Compression, Decoder, Encoder, Filter, Transformations};
use std::{collections::HashMap, path::Path};

#[cfg(test)]
mod benchmark;
mod heif;
mod jpeg_webp;
mod svg;
mod visual;

#[derive(Clone, Copy)]
pub enum Source {
    Local,
    Upload,
}

impl Source {
    const UPLOAD_PIXELS: u64 = 32_000_000;
    fn check_dimensions(self, width: u32, height: u32) -> Result<()> {
        let pixels = u64::from(width) * u64::from(height);
        ensure!(
            pixels > 0 && pixels <= isize::MAX as u64 / 4,
            "图片尺寸超出可用地址范围"
        );
        if matches!(self, Self::Upload) {
            ensure!(
                pixels <= Self::UPLOAD_PIXELS,
                "局域网上传超过 3200 万像素，请在桌面端直接打开原图"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Webp,
    Heic,
    Heif,
    Avif,
    Svg,
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        Self::from_extension(path.extension()?.to_str()?)
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        if ext.eq_ignore_ascii_case("png") {
            Some(Self::Png)
        } else if ["jpg", "jpeg", "jfif"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
        {
            Some(Self::Jpeg)
        } else if ext.eq_ignore_ascii_case("webp") {
            Some(Self::Webp)
        } else if ext.eq_ignore_ascii_case("heic") {
            Some(Self::Heic)
        } else if ext.eq_ignore_ascii_case("heif") {
            Some(Self::Heif)
        } else if ext.eq_ignore_ascii_case("avif") {
            Some(Self::Avif)
        } else if ext.eq_ignore_ascii_case("svg") {
            Some(Self::Svg)
        } else {
            None
        }
    }

    pub fn is_heif(self) -> bool {
        matches!(self, Self::Heic | Self::Heif | Self::Avif)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Heic => "HEIC",
            Self::Heif => "HEIF",
            Self::Avif => "AVIF",
            Self::Svg => "SVG",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Heic => "image/heic",
            Self::Heif => "image/heif",
            Self::Avif => "image/avif",
            Self::Svg => "image/svg+xml",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Heic => "heic",
            Self::Heif => "heif",
            Self::Avif => "avif",
            Self::Svg => "svg",
        }
    }
}

#[derive(Debug, Copy, Clone, Default, Eq, PartialEq, Hash)]
pub enum Mode {
    High,
    #[default]
    Balanced,
    Extreme,
    Lossless,
}

impl Mode {
    fn min_score(self) -> f64 {
        match self {
            Self::High => 90.,
            Self::Balanced => 82.,
            Self::Extreme => 72.,
            Self::Lossless => 100.,
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "high" | "visual" => Some(Self::High),
            "balanced" | "auto" => Some(Self::Balanced),
            "extreme" | "compact" => Some(Self::Extreme),
            "lossless" => Some(Self::Lossless),
            _ => None,
        }
    }
}

pub use heif::preview_png;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Target {
    Original,
    Smart,
    Fixed(Format),
}

impl Target {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "original" => Some(Self::Original),
            "smart" => Some(Self::Smart),
            _ => Format::from_extension(value)
                .filter(|f| *f != Format::Svg)
                .map(Self::Fixed),
        }
    }
}

pub struct Compressed {
    pub score: Option<f64>,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub method: &'static str,
}

#[cfg(test)]
pub fn process(
    bytes: &[u8],
    format: Format,
    mode: Mode,
    target: Option<Format>,
) -> Result<Compressed> {
    Source::Local.process(bytes, format, mode, target)
}

impl Source {
    pub fn export(
        self,
        bytes: &[u8],
        format: Format,
        mode: Mode,
        target: Target,
    ) -> Result<(Format, Compressed)> {
        match target {
            Target::Smart if format != Format::Svg => visual::smart(bytes, format, mode, self),
            Target::Fixed(dst) => Ok((dst, self.process(bytes, format, mode, Some(dst))?)),
            // Keep scalable artwork as vectors. Rasterizing requires an explicit target.
            Target::Original | Target::Smart => {
                Ok((format, self.process(bytes, format, mode, None)?))
            }
        }
    }

    pub fn process(
        self,
        bytes: &[u8],
        format: Format,
        mode: Mode,
        target: Option<Format>,
    ) -> Result<Compressed> {
        let target = target.unwrap_or(format);
        if format == Format::Svg && target == Format::Svg {
            return svg::compress(bytes);
        }
        visual::process(bytes, format, mode, target, self)
    }
}

struct Picture {
    w: u32,
    h: u32,
    pixels: Vec<RGBA>,
    opaque: bool,
    grayscale: bool,
    info: png::Info<'static>,
}

fn pixel_buffer(size: usize) -> Result<Vec<u8>> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(size)
        .map_err(|_| anyhow::anyhow!("内存不足，无法按原尺寸读取图片"))?;
    pixels.resize(size, 0);
    Ok(pixels)
}

fn decode(bytes: &[u8]) -> Result<Picture> {
    decode_png(bytes, Source::Local)
}

fn decode_png(bytes: &[u8], source: Source) -> Result<Picture> {
    let mut dec = Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(Transformations::EXPAND);
    let mut r = dec.read_info()?;
    let src = r.info();
    let grayscale = matches!(
        src.color_type,
        ColorType::Grayscale | ColorType::GrayscaleAlpha
    );
    ensure!(src.animation_control.is_none(), "动图已跳过，避免丢帧");
    ensure!(
        src.bit_depth != png::BitDepth::Sixteen,
        "暂不处理 16 位 PNG"
    );
    source.check_dimensions(src.width, src.height)?;
    ensure!(
        src.coding_independent_code_points
            .is_none_or(|c| c.color_primaries == 1
                && c.transfer_function == 13
                && c.matrix_coefficients == 0
                && c.is_video_full_range_image)
            && src.mastering_display_color_volume.is_none()
            && src.content_light_level.is_none(),
        "暂不支持此 PNG 的色彩或 HDR 信息，已保留原图"
    );
    let mut info = png::Info::with_size(src.width, src.height);
    info.srgb = src.srgb;
    info.source_gamma = src.gamma();
    info.source_chromaticities = src.chromaticities();
    info.icc_profile = src.icc_profile.clone();
    let mut buf = pixel_buffer(
        r.output_buffer_size()
            .ok_or_else(|| anyhow::anyhow!("PNG 画布过大"))?,
    )?;
    let frame = r.next_frame(&mut buf)?;
    // eXIf can follow the image data. Read through IEND before copying orientation.
    r.finish()?;
    info.exif_metadata = r.info().exif_metadata.clone();
    let pixels: Vec<_> = buf[..frame.buffer_size()]
        .chunks_exact(frame.color_type.samples())
        .map(|p| match *p {
            [g] => RGBA::new(g, g, g, 255),
            [g, a] => RGBA::new(g, g, g, a),
            [r, g, b] => RGBA::new(r, g, b, 255),
            [r, g, b, a] => RGBA::new(r, g, b, a),
            _ => unreachable!(),
        })
        .collect();
    let opaque = pixels.iter().all(|p| p.a == 255);
    Ok(Picture {
        w: frame.width,
        h: frame.height,
        pixels,
        opaque,
        grayscale,
        info,
    })
}

impl Picture {
    fn display_dimensions(&self) -> (u32, u32) {
        let orientation = self
            .info
            .exif_metadata
            .as_deref()
            .and_then(image::metadata::Orientation::from_exif_chunk);
        if orientation.is_some_and(|o| o.to_exif() >= 5) {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        }
    }

    fn check_export_color(&self) -> Result<()> {
        if self.info.srgb.is_none() && self.info.icc_profile.is_none() {
            let mut standard = png::Info::with_size(1, 1);
            standard.srgb = Some(png::SrgbRenderingIntent::Perceptual);
            ensure!(
                self.info
                    .source_gamma
                    .is_none_or(|v| Some(v) == standard.gamma())
                    && self
                        .info
                        .source_chromaticities
                        .is_none_or(|v| Some(v) == standard.chromaticities()),
                "此 PNG 使用特殊色彩参数，请保留 PNG 格式，或先转换为 sRGB"
            );
        }
        Ok(())
    }
    fn encode(&self, data: &[u8], palette: Option<&[RGBA]>) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let packed;
            let mut data = data;
            let mut enc = Encoder::with_info(&mut bytes, self.info.clone())?;
            enc.set_compression(Compression::Balanced);
            if let Some(pal) = palette {
                enc.set_color(ColorType::Indexed);
                let depth = match pal.len() {
                    1..=2 => BitDepth::One,
                    3..=4 => BitDepth::Two,
                    5..=16 => BitDepth::Four,
                    _ => BitDepth::Eight,
                };
                enc.set_depth(depth);
                if depth != BitDepth::Eight {
                    // PNG starts each scanline on a byte boundary, high bits first.
                    let bits = depth as usize;
                    let stride = (self.w as usize * bits).div_ceil(8);
                    let mut pixels = vec![0; stride * self.h as usize];
                    for (row, dst) in data
                        .chunks_exact(self.w as usize)
                        .zip(pixels.chunks_exact_mut(stride))
                    {
                        for (x, index) in row.iter().enumerate() {
                            let bit = x * bits;
                            dst[bit / 8] |= index << (8 - bits - bit % 8);
                        }
                    }
                    packed = pixels;
                    data = &packed;
                }
                enc.set_filter(Filter::NoFilter);
                enc.set_palette(pal.iter().flat_map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>());
                if let Some(k) = pal.iter().rposition(|p| p.a != 255) {
                    enc.set_trns(pal[..=k].iter().map(|p| p.a).collect::<Vec<_>>());
                }
            } else {
                enc.set_color(match (self.grayscale, self.opaque) {
                    (true, true) => ColorType::Grayscale,
                    (true, false) => ColorType::GrayscaleAlpha,
                    (false, true) => ColorType::Rgb,
                    (false, false) => ColorType::Rgba,
                });
                enc.set_filter(Filter::Paeth);
            }
            let mut writer = enc.write_header()?;
            writer.write_image_data(data)?;
            writer.finish()?;
        }
        Ok(bytes)
    }
    // Keep distinct RGBA values, even the RGB under fully transparent pixels.
    fn exact_palette(&self) -> Result<Option<Vec<u8>>> {
        if self.grayscale {
            return Ok(None);
        }
        let mut colors = HashMap::new();
        let mut palette = Vec::new();
        let mut indices = Vec::new();
        for &pixel in &self.pixels {
            if let Some(&i) = colors.get(&pixel) {
                indices.push(i);
            } else {
                if palette.len() == 256 {
                    return Ok(None);
                }
                let i = palette.len() as u8;
                colors.insert(pixel, i);
                palette.push(pixel);
                indices.push(i);
            }
        }
        self.encode(&indices, Some(&palette)).map(Some)
    }

    fn quantize(&self, colors: u32, dither: f32) -> Result<Vec<u8>> {
        let mut attr = imagequant::new();
        attr.set_speed(3)?;
        // All modes compare the same palette candidates after decoding.
        attr.set_quality(60, 100)?;
        attr.set_max_colors(colors)?;
        let mut im = attr.new_image_borrowed(&self.pixels, self.w as usize, self.h as usize, 0.)?;
        let mut q = attr.quantize(&mut im)?;
        q.set_dithering_level(dither)?;
        let (pal, idx) = q.remapped(&mut im)?;
        self.encode(&idx, Some(&pal))
    }
    // Quantize residuals against the same reconstructed neighbours as the PNG Paeth filter.
    // The error bound applies per sample, so it cannot accumulate across the scanline.
    fn predict(&self, tol: i32) -> Result<Vec<u8>> {
        let channels = if self.grayscale { 1 } else { 3 };
        let n = channels + usize::from(!self.opaque);
        let stride = self.w as usize * n;
        let mut data: Vec<u8> = Vec::with_capacity(n * self.pixels.len());
        for p in &self.pixels {
            for ch in 0..n {
                let alpha = ch == channels;
                let v = if alpha { p.a } else { [p.r, p.g, p.b][ch] };
                let i = data.len();
                if alpha || v == 0 || v == 255 || tol == 0 {
                    data.push(v);
                    continue;
                }
                let left = i % stride >= n;
                let a = if left { data[i - n] as i32 } else { 0 };
                let b = if i >= stride {
                    data[i - stride] as i32
                } else {
                    0
                };
                let c = if left && i >= stride {
                    data[i - stride - n] as i32
                } else {
                    0
                };
                let da = (b - c).abs();
                let db = (a - c).abs();
                let dc = (a + b - 2 * c).abs();
                let pred = if da <= db && da <= dc {
                    a
                } else if db <= dc {
                    b
                } else {
                    c
                };
                let delta = v as i32 - pred;
                let step = 2 * tol + 1;
                let rounded = (delta.abs() + tol) / step * step;
                data.push((pred + delta.signum() * rounded).clamp(0, 255) as u8);
            }
        }
        self.encode(&data, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_dimensions_and_mode_defaults() {
        assert_eq!(Mode::default(), Mode::Balanced);
        assert!(Source::Local.check_dimensions(12000, 12000).is_ok());
        assert!(Source::Upload.check_dimensions(12000, 12000).is_err());
        assert!(Source::Local.check_dimensions(u32::MAX, u32::MAX).is_err());
        assert_eq!(Format::from_extension("JFIF"), Some(Format::Jpeg));
    }
    #[test]
    fn png_orientation_before_and_after_idat() -> Result<()> {
        let orientation = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut info = png::Info::with_size(3, 2);
        info.color_type = ColorType::Rgb;
        info.exif_metadata = Some(orientation.as_slice().into());
        let mut bytes = vec![];
        let mut writer = Encoder::with_info(&mut bytes, info)?.write_header()?;
        writer.write_image_data(&[255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0])?;
        writer.finish()?;
        for tail in [false, true] {
            if tail {
                let start = bytes.windows(4).position(|s| s == b"eXIf").unwrap() - 4;
                let exif = bytes
                    .drain(start..start + 12 + orientation.len())
                    .collect::<Vec<_>>();
                bytes.splice(bytes.len() - 12..bytes.len() - 12, exif);
            }
            let out = process(&bytes, Format::Png, Mode::Lossless, Some(Format::Webp))?;
            let image = image::load_from_memory(&out.bytes)?.into_rgb8();
            assert_eq!(image.dimensions(), (2, 3));
            assert_eq!(image[(0, 0)].0, [0, 0, 255]);
            assert_eq!(image[(1, 0)].0, [255, 0, 0]);
            for mode in [Mode::High, Mode::Lossless] {
                let png = process(&bytes, Format::Png, mode, None)?;
                assert_eq!((png.width, png.height), (2, 3));
                assert_eq!(
                    decode(&png.bytes)?.info.exif_metadata.as_deref(),
                    Some(orientation.as_slice())
                );
            }
        }
        Ok(())
    }

    #[test]
    fn png_conversion_refuses_to_drop_nonstandard_gamma() -> Result<()> {
        let mut bytes = vec![];
        let mut enc = Encoder::new(&mut bytes, 8, 8);
        enc.set_source_gamma(png::ScaledFloat::new(1.));
        let mut w = enc.write_header()?;
        w.write_image_data(&[128; 64])?;
        w.finish()?;
        assert!(process(&bytes, Format::Png, Mode::Lossless, Some(Format::Webp)).is_err());
        let (fmt, out) =
            Source::Upload.export(&bytes, Format::Png, Mode::Lossless, Target::Smart)?;
        assert_eq!(fmt, Format::Png);
        assert!(out.bytes.len() <= bytes.len());
        Ok(())
    }
    #[test]
    fn visual_transcodes_every_raster_pair() -> Result<()> {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48"><rect width="32" height="48" fill="red"/></svg>"#;
        for src in [Format::Png, Format::Jpeg, Format::Webp] {
            let first = process(svg, Format::Svg, Mode::High, Some(src))?;
            let signature = |f| match f {
                Format::Png => image::ImageFormat::Png,
                Format::Jpeg => image::ImageFormat::Jpeg,
                _ => image::ImageFormat::WebP,
            };
            assert_eq!(image::guess_format(&first.bytes)?, signature(src));
            for dst in [Format::Png, Format::Jpeg, Format::Webp] {
                let out = process(&first.bytes, src, Mode::High, Some(dst))?;
                assert_eq!(image::guess_format(&out.bytes)?, signature(dst));
                let check = if dst == Format::Png {
                    let p = decode(&out.bytes)?;
                    image::RgbaImage::from_fn(p.w, p.h, |x, y| {
                        let v = p.pixels[(y * p.w + x) as usize];
                        image::Rgba([v.r, v.g, v.b, v.a])
                    })
                } else {
                    image::load_from_memory(&out.bytes)?.to_rgba8()
                };
                assert_eq!(check.dimensions(), (64, 48));
                assert!(check[(8, 8)][0] > 245 && check[(8, 8)][1] < 10);
                if src == Format::Jpeg || dst == Format::Jpeg {
                    assert!(check[(60, 40)].0.iter().all(|&x| x > 245));
                } else {
                    assert_eq!(check[(60, 40)][3], 0)
                }
            }
        }
        Ok(())
    }
    #[test]
    fn all_modes_keep_alpha_and_never_expand() -> Result<()> {
        let bytes = include_bytes!("../assets/yangmei-96.png");
        let a = decode(bytes)?;
        let mut previous_size = bytes.len();
        for mode in [Mode::Lossless, Mode::High, Mode::Balanced, Mode::Extreme] {
            let out = process(bytes, Format::Png, mode, None)?;
            assert!(out.bytes.len() <= previous_size);
            previous_size = out.bytes.len();
            assert!(out.bytes == bytes || out.score.is_some_and(|score| score >= mode.min_score()));
            let b = decode(&out.bytes)?;
            assert!(a.pixels.iter().zip(b.pixels).all(|(p, q)| p.a == q.a));
        }
        assert!(process(bytes, Format::Png, Mode::Lossless, Some(Format::Jpeg)).is_err());
        Ok(())
    }
    fn fixture() -> Picture {
        let pixels = (0..4096u32)
            .map(|i| RGBA::new((i / 16) as u8, (i % 256) as u8, 205, (i % 64 * 4) as u8))
            .collect();
        Picture {
            w: 64,
            h: 64,
            info: png::Info::with_size(64, 64),
            opaque: false,
            grayscale: false,
            pixels,
        }
    }
    #[test]
    fn exact_rgba_roundtrip() {
        let src = fixture();
        let data = process(&src.predict(0).unwrap(), Format::Png, Mode::Lossless, None)
            .unwrap()
            .bytes;
        assert_eq!(decode(&data).unwrap().pixels, src.pixels);
    }
    #[test]
    fn error_bound_and_alpha() {
        let src = fixture();
        for t in 1..=6 {
            let dst = decode(&src.predict(t).unwrap()).unwrap();
            for (p, q) in src.pixels.iter().zip(dst.pixels) {
                let bound = t as u8;
                assert_eq!(p.a, q.a);
                assert!(
                    p.r.abs_diff(q.r) <= bound
                        && p.g.abs_diff(q.g) <= bound
                        && p.b.abs_diff(q.b) <= bound
                );
            }
        }
    }
    #[test]
    fn compact_preserves_dimensions_and_transparency() {
        let data = process(
            &fixture().predict(0).unwrap(),
            Format::Png,
            Mode::Extreme,
            None,
        )
        .unwrap()
        .bytes;
        let img = decode(&data).unwrap();
        assert_eq!((img.w, img.h, img.opaque), (64, 64, false));
    }
    #[test]
    fn packed_palette_round_trip_on_odd_widths() -> Result<()> {
        for count in [1, 2, 3, 5, 16, 17, 256] {
            let image = Picture {
                w: 37,
                h: 11,
                pixels: (0..37 * 11)
                    .map(|i| {
                        let n = (i % count) as u8;
                        RGBA::new(n, 87, 255 - n, n)
                    })
                    .collect(),
                opaque: false,
                grayscale: false,
                info: png::Info::with_size(37, 11),
            };
            let output = image.exact_palette()?.unwrap();
            assert_eq!(decode(&output)?.pixels, image.pixels);
        }
        Ok(())
    }

    #[test]
    fn small_mode_avoids_expanding_smooth_gradients() -> Result<()> {
        let gradient = Picture {
            w: 512,
            h: 256,
            opaque: false,
            grayscale: false,
            info: png::Info::with_size(512, 256),
            pixels: (0..256)
                .flat_map(|y| {
                    (0..512).map(move |x| {
                        RGBA::new((x / 2) as u8, (y / 3) as u8, 120, ((2 * y + x) / 4) as u8)
                    })
                })
                .collect(),
        };
        let direct = gradient.predict(0)?;
        let compact = process(&direct, Format::Png, Mode::Extreme, None)?.bytes;
        assert!(compact.len() <= direct.len());
        let output = decode(&compact)?;
        assert!(
            gradient
                .pixels
                .iter()
                .zip(output.pixels)
                .all(|(p, q)| p.a == q.a)
        );
        Ok(())
    }

    #[test]
    fn grayscale_alpha_keeps_two_channels() -> Result<()> {
        let mut src = fixture();
        src.grayscale = true;
        for p in &mut src.pixels {
            p.g = p.r;
            p.b = p.r;
        }
        let out = process(&src.predict(0)?, Format::Png, Mode::Lossless, None)?.bytes;
        let check = decode(&out)?;
        assert!(check.grayscale && !check.opaque);
        assert_eq!(src.pixels, check.pixels);
        Ok(())
    }

    #[test]
    fn rejects_invalid_data() {
        assert!(decode(b"broken").is_err());
    }
}

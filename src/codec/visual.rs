//! Candidate selection for visual compression and explicit format conversions.
use super::{Compressed, Format, Mode, Picture, Source, decode, decode_png, jpeg_webp::Raster};
use anyhow::{Context, Result, ensure};
use fast_ssim2::{PixelFormat, PixelView, compute_ssimulacra2};
use image::{ColorType, RgbaImage, imageops, metadata::Orientation};
use imagequant::RGBA;

const TILE: usize = 512;

fn composite(pixel: [u8; 4], bg: u8) -> [u8; 3] {
    let [r, g, b, a] = pixel;
    let a = u32::from(a);
    [r, g, b].map(|v| ((u32::from(v) * a + u32::from(bg) * (255 - a) + 127) / 255) as u8)
}

// Bound metric memory. Every pixel participates, including partial tiles at the edges.
// A high average over a mostly flat screenshot must not conceal a damaged glyph.
fn assess(
    mode: Mode,
    w: u32,
    h: u32,
    a: impl Fn(usize) -> [u8; 4],
    b: impl Fn(usize) -> [u8; 4],
) -> Result<Option<f64>> {
    let (w, h) = (w as usize, h as usize);
    let (peak, rms) = match mode {
        Mode::Balanced => (60, 14),
        Mode::Extreme => (72, 18),
        _ => (48, 10),
    };
    let mut worst = 100f64;
    let mut left = Vec::new();
    let mut right = Vec::new();
    for y in (0..h).step_by(TILE) {
        for x in (0..w).step_by(TILE) {
            let (tw, th) = (TILE.min(w - x), TILE.min(h - y));
            let mut transparent = false;
            for bg in [0, 255] {
                if bg == 255 && !transparent {
                    break;
                }
                left.clear();
                right.clear();
                for j in y..y + th {
                    let mut errors = [0u32; TILE / 16];
                    for i in x..x + tw {
                        let k = j * w + i;
                        let (p, q) = (a(k), b(k));
                        if p[3] != q[3] {
                            return Ok(None);
                        }
                        transparent |= p[3] != 255;
                        let (p, q) = (composite(p, bg), composite(q, bg));
                        for c in 0..3 {
                            let delta = u32::from(p[c].abs_diff(q[c]));
                            if delta > peak {
                                return Ok(None);
                            }
                            errors[(i - x) / 16] += delta * delta;
                        }
                        left.extend(p);
                        right.extend(q);
                    }
                    for (k, sum) in errors.iter().enumerate().take(tw.div_ceil(16)) {
                        if *sum > (tw - 16 * k).min(16) as u32 * 3 * rms * rms {
                            return Ok(None);
                        }
                    }
                }
                if left == right {
                    continue;
                }
                let l =
                    PixelView::new(&left, tw as u32, th as u32, tw * 3, PixelFormat::RGB8_SRGB)?;
                let r =
                    PixelView::new(&right, tw as u32, th as u32, tw * 3, PixelFormat::RGB8_SRGB)?;
                let score = compute_ssimulacra2(&l, &r)?;
                if !score.is_finite() || score < mode.min_score() {
                    return Ok(None);
                }
                worst = worst.min(score);
            }
        }
    }
    Ok(Some(worst))
}

struct Search {
    best: Option<Compressed>,
    limit: usize,
    width: u32,
    height: u32,
    mode: Mode,
}
impl Search {
    fn new(mode: Mode, limit: usize) -> Self {
        Self {
            mode,
            limit,
            width: 0,
            height: 0,
            best: None,
        }
    }
    fn consider(&mut self, bytes: Vec<u8>, method: &'static str, score: Option<f64>) {
        if bytes.len() < self.limit {
            self.limit = bytes.len();
            self.best = Some(Compressed {
                width: self.width,
                height: self.height,
                bytes,
                method,
                score,
            });
        }
    }
    fn finish(self, source: Option<&[u8]>) -> Result<Compressed> {
        if let Some(out) = self.best {
            return Ok(out);
        }
        let original = source.context("此格式无法达到视觉质量要求，请换用 PNG 或 WebP")?;
        Ok(Compressed {
            bytes: original.to_vec(),
            width: self.width,
            height: self.height,
            method: "保留原图",
            score: None,
        })
    }
}

pub(super) fn process(
    bytes: &[u8],
    src: Format,
    mode: Mode,
    dst: Format,
    source: Source,
) -> Result<Compressed> {
    ensure!(dst != Format::Svg, "位图不能直接转换成矢量图");
    ensure!(
        dst != Format::Jpeg || mode != Mode::Lossless,
        "JPEG 不支持像素无损，请更换输出格式或压缩模式"
    );
    let original = (src == dst).then_some(bytes);
    let mut search = Search::new(mode, original.map_or(usize::MAX, <[u8]>::len));
    if src == Format::Png && dst == Format::Png {
        search.png(&decode_png(bytes, source)?)?;
    } else {
        let mut image = load(bytes, src, mode, source)?;
        if src != dst {
            image = image.convert(dst)?;
        }
        if dst == Format::Png {
            search.png(&image.into_picture())?;
        } else {
            search.raster(&image, dst)?;
        }
    }
    search.finish(original)
}

fn from_png(p: Picture) -> Result<Raster> {
    p.check_export_color()?;
    Ok(Raster {
        width: p.w,
        height: p.h,
        color: ColorType::Rgba8,
        pixels: p
            .pixels
            .into_iter()
            .flat_map(|p| [p.r, p.g, p.b, p.a])
            .collect(),
        icc: p.info.icc_profile.map(|v| v.into_owned()),
        exif: p.info.exif_metadata.map(|v| v.into_owned()),
        xmp: None,
    })
}

fn load(bytes: &[u8], src: Format, mode: Mode, source: Source) -> Result<Raster> {
    match src {
        Format::Svg => super::svg::rasterize(bytes, source),
        Format::Png => from_png(decode_png(bytes, source)?),
        Format::Heic | Format::Heif | Format::Avif => {
            super::heif::decode(bytes, src, source, mode == Mode::Lossless)
        }
        _ => Raster::decode(bytes, src, source),
    }
}

// Every candidate must be measured against the same decoded input. Never
// transcode an already compressed winner, or compare a format to itself twice.
pub(super) fn smart(
    bytes: &[u8],
    src: Format,
    mode: Mode,
    source: Source,
) -> Result<(Format, Compressed)> {
    let mut original = Search::new(mode, bytes.len());
    let raster = if src == Format::Png {
        let picture = decode_png(bytes, source)?;
        original.png(&picture)?;
        from_png(picture)
    } else {
        let image = load(bytes, src, mode, source)?;
        if src == Format::Jpeg && mode == Mode::Lossless {
            // The unchanged JPEG itself is eligible, but re-encoding it is not.
            (original.width, original.height) = image.display_dimensions();
        } else {
            original.raster(&image, src)?;
        }
        Ok(image)
    };
    let mut output = src;
    let mut best = original.finish(Some(bytes))?;
    // Both web formats use the same orientation-corrected, unflattened pixels.
    // Non-exportable profiles can still be safely optimized in the source format.
    if let Ok(image) = raster.and_then(|p| p.convert(Format::Webp)) {
        for dst in [Format::Webp, Format::Avif] {
            if dst == src {
                continue;
            }
            let mut candidate = Search::new(mode, usize::MAX);
            // Optional encoders have their own limits (e.g. WebP dimensions).
            if candidate.raster(&image, dst).is_ok()
                && let Some(smaller) = candidate.best
                && smaller.bytes.len() < best.bytes.len()
            {
                output = dst;
                best = smaller;
            }
        }
    }
    Ok((output, best))
}

impl Raster {
    fn display_dimensions(&self) -> (u32, u32) {
        if self.orientation().to_exif() >= 5 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    fn pixel(&self, i: usize) -> [u8; 4] {
        let n = self.color.bytes_per_pixel() as usize;
        match &self.pixels[i * n..i * n + n] {
            [g] => [*g, *g, *g, 255],
            [r, g, b] => [*r, *g, *b, 255],
            [r, g, b, a] => [*r, *g, *b, *a],
            _ => unreachable!(),
        }
    }

    // Bake orientation into exported pixels. Do not copy source-only EXIF/XMP thumbnails.
    fn convert(mut self, dst: Format) -> Result<Self> {
        ensure!(
            self.icc
                .as_ref()
                .is_none_or(|icc| icc.get(16..20) == Some(b"RGB ")),
            "转换仅支持 RGB 色彩配置"
        );
        let orientation = self.orientation();
        self.exif = None;
        self.xmp = None;
        if self.color != ColorType::Rgba8 {
            self.pixels = (0..self.width as usize * self.height as usize)
                .flat_map(|i| self.pixel(i))
                .collect();
            self.color = ColorType::Rgba8;
        }
        if orientation != Orientation::NoTransforms {
            // Only RGBA8 reaches this point. Avoid linking transforms for all
            // the other channel layouts and bit depths in DynamicImage.
            let mut rgba = RgbaImage::from_raw(self.width, self.height, self.pixels)
                .context("图片数据不完整")?;
            match orientation {
                Orientation::Rotate90 | Orientation::Rotate90FlipH => {
                    rgba = imageops::rotate90(&rgba)
                }
                Orientation::Rotate270 | Orientation::Rotate270FlipH => {
                    rgba = imageops::rotate270(&rgba)
                }
                Orientation::Rotate180 => imageops::rotate180_in_place(&mut rgba),
                Orientation::FlipVertical => imageops::flip_vertical_in_place(&mut rgba),
                _ => {}
            }
            if matches!(
                orientation,
                Orientation::FlipHorizontal
                    | Orientation::Rotate90FlipH
                    | Orientation::Rotate270FlipH
            ) {
                imageops::flip_horizontal_in_place(&mut rgba);
            }
            self.width = rgba.width();
            self.height = rgba.height();
            self.pixels = rgba.into_raw();
        }
        let (pixels, _) = self.pixels.as_chunks::<4>();
        if dst == Format::Jpeg || pixels.iter().all(|p| p[3] == 255) {
            self.pixels = pixels.iter().flat_map(|&p| composite(p, 255)).collect();
            self.color = ColorType::Rgb8;
        }
        Ok(self)
    }

    fn into_picture(self) -> Picture {
        let mut info = png::Info::with_size(self.width, self.height);
        info.icc_profile = self.icc.clone().map(Into::into);
        let pixels = (0..self.width as usize * self.height as usize)
            .map(|i| {
                let [r, g, b, a] = self.pixel(i);
                RGBA::new(r, g, b, a)
            })
            .collect();
        Picture {
            w: self.width,
            h: self.height,
            pixels,
            opaque: self.color == ColorType::Rgb8,
            grayscale: false,
            info,
        }
    }
}

impl Search {
    fn png(&mut self, p: &Picture) -> Result<()> {
        (self.width, self.height) = p.display_dimensions();
        let mut exact = p.predict(0)?;
        if let Some(palette) = p.exact_palette()?
            && palette.len() < exact.len()
        {
            exact = palette
        }
        let mut options = oxipng::Options::from_preset(2);
        options.grayscale_reduction = p.info.icc_profile.is_none();
        let optimized = oxipng::optimize_from_memory(&exact, &options).unwrap_or(exact);
        self.png_candidate(p, optimized, "PNG 无损优化", true)?;
        if self.mode == Mode::Lossless || self.limit < p.pixels.len() / 100 {
            return Ok(());
        }
        let try_palette = !p.grayscale && self.limit > p.pixels.len() / 4;
        let tolerances: &[i32] = match self.mode {
            Mode::High => &[1, 2, 3],
            Mode::Balanced => &[1, 2, 3, 4],
            Mode::Extreme => &[1, 2, 3, 4, 6],
            Mode::Lossless => unreachable!(),
        };
        for &tol in tolerances {
            if !self.png_candidate(p, p.predict(tol)?, "PNG 真彩预测", false)? {
                break;
            }
        }
        if try_palette {
            for (colors, dither) in [(256, 0.5), (128, 0.), (64, 0.)] {
                let Ok(buf) = p.quantize(colors, dither) else {
                    break;
                };
                if !self.png_candidate(p, buf, "PNG 调色板", false)? {
                    break;
                }
            }
        }
        Ok(())
    }
    fn png_candidate(
        &mut self,
        p: &Picture,
        bytes: Vec<u8>,
        method: &'static str,
        lossless: bool,
    ) -> Result<bool> {
        if bytes.len() >= self.limit {
            return Ok(true);
        }
        let q = decode(&bytes)?;
        ensure!((p.w, p.h) == (q.w, q.h), "尺寸校验未通过");
        if p.info.icc_profile != q.info.icc_profile
            || p.info.exif_metadata != q.info.exif_metadata
            || p.info.srgb != q.info.srgb
            || p.info.source_gamma != q.info.source_gamma
            || p.info.source_chromaticities != q.info.source_chromaticities
        {
            return Ok(false);
        }
        let score = if lossless {
            ensure!(p.pixels == q.pixels, "无损校验未通过");
            Some(100.)
        } else {
            let rgba = |p: RGBA| [p.r, p.g, p.b, p.a];
            let Some(s) = assess(
                self.mode,
                p.w,
                p.h,
                |i| rgba(p.pixels[i]),
                |i| rgba(q.pixels[i]),
            )?
            else {
                return Ok(false);
            };
            Some(s)
        };
        self.consider(bytes, method, score);
        Ok(true)
    }

    fn raster(&mut self, p: &Raster, dst: Format) -> Result<()> {
        (self.width, self.height) = p.display_dimensions();
        if dst.is_heif() {
            return self.heif(p, dst);
        }
        let mut exact_webp_size = None;
        if dst == Format::Webp {
            let exact = p.webp(None, 100, true)?;
            exact_webp_size = Some(exact.len());
            let competitive = exact.len() / 2 <= self.limit && exact.len() <= p.pixels.len() / 2;
            self.raster_candidate(p, dst, exact, "WebP 像素无损", true)?;
            if self.mode == Mode::Lossless {
                return Ok(());
            }
            // Avoid multiple slow VP8L passes for photographic data.
            if competitive && u64::from(p.width) * u64::from(p.height) <= 1_000_000 {
                for near in [85, 65] {
                    if !self.raster_candidate(
                        p,
                        dst,
                        p.webp(None, near, true)?,
                        "WebP 近无损",
                        false,
                    )? {
                        break;
                    }
                }
            }
        }
        let mode = self.mode;
        let mut encode = |q, full| -> Result<bool> {
            if dst == Format::Jpeg {
                self.raster_candidate(
                    p,
                    dst,
                    p.encode_jpeg(q, full)?,
                    if full { "JPEG 4:4:4" } else { "JPEG 4:2:0" },
                    false,
                )
            } else {
                self.raster_candidate(p, dst, p.webp(Some(q), 100, full)?, "WebP 感知压缩", false)
            }
        };
        // Search for the lowest passing quality for each sampling strategy.
        for full in [true, false] {
            if !full
                && (p.color == ColorType::L8
                    || (dst == Format::Webp
                        && u64::from(p.width) * u64::from(p.height) > 1_000_000))
            {
                break;
            }
            let (mut lo, mut hi) = (40u8, 100u8);
            let mut q = match mode {
                Mode::High => 92,
                Mode::Balanced => 84,
                Mode::Extreme => 72,
                Mode::Lossless => unreachable!(),
            };
            for _ in 0..7 {
                if encode(q, full)? {
                    hi = q - 1;
                } else {
                    lo = q + 1;
                }
                if lo > hi {
                    break;
                }
                q = lo + (hi - lo).div_ceil(2);
            }
        }
        // VP8 chroma subsampling can fail the local edge guard even at Q100.
        // Try a bounded RGB rounding step with VP8L, never round alpha.
        if exact_webp_size == Some(self.limit)
            && self.best.is_some()
            && u64::from(p.width) * u64::from(p.height) <= 1_000_000
        {
            let mut rounded = Raster {
                pixels: p.pixels.clone(),
                color: p.color,
                width: p.width,
                height: p.height,
                icc: p.icc.clone(),
                exif: p.exif.clone(),
                xmp: p.xmp.clone(),
            };
            for step in [4u16, 8, 16] {
                let stride = p.color.bytes_per_pixel() as usize;
                for (dst, src) in rounded
                    .pixels
                    .chunks_exact_mut(stride)
                    .zip(p.pixels.chunks_exact(stride))
                {
                    for i in 0..3 {
                        dst[i] = (((u16::from(src[i]) + step / 2) / step) * step).min(255) as u8;
                    }
                }
                if !self.raster_candidate(
                    p,
                    dst,
                    rounded.webp(None, 100, true)?,
                    "WebP 真彩近无损",
                    false,
                )? {
                    break;
                }
            }
        }
        Ok(())
    }

    fn heif(&mut self, p: &Raster, dst: Format) -> Result<()> {
        use heifer::{
            EncodeFormat::{Lossless, Ycbcr420, Ycbcr444},
            EncodeSpeed::{Fast, Medium},
        };
        let avif = dst == Format::Avif;
        let transparent =
            p.color == ColorType::Rgba8 && p.pixels.as_chunks::<4>().0.iter().any(|v| v[3] != 255);
        let exact = |search: &mut Self, bytes| {
            search.raster_candidate(
                p,
                dst,
                bytes,
                if avif {
                    "AVIF 像素无损"
                } else {
                    "HEIF 像素无损"
                },
                true,
            )
        };
        let layers = if self.mode == Mode::Lossless || transparent {
            let bytes = p.encode_heif(dst, Lossless, 100, Fast)?;
            let layers = if avif && self.mode != Mode::Lossless {
                Some(super::heif::AvifLayers::new(p, &bytes)?)
            } else {
                None
            };
            exact(self, bytes)?;
            if layers.is_none() {
                return Ok(());
            }
            layers
        } else {
            None
        };
        let method = match (avif, transparent) {
            (true, true) => "AVIF · 透明通道无损",
            (true, false) => "AVIF · AV1",
            _ => "HEIF · HEVC",
        };
        let area = u64::from(p.width) * u64::from(p.height);
        let speed = if avif { Medium } else { Fast };
        let attempts = if area > 4_000_000 {
            4
        } else if avif {
            6
        } else {
            4
        };
        // 4:2:0 can pass at a higher Q even if the first trial fails. Search
        // both sampling families before falling back to a much larger exact file.
        for sampling in [Ycbcr420, Ycbcr444] {
            let (mut lo, mut hi) = (15u8, 101u8);
            let mut q = match self.mode {
                Mode::High => 90,
                Mode::Balanced => 78,
                Mode::Extreme => 60,
                Mode::Lossless => unreachable!(),
            };
            for step in 0..attempts {
                let bytes = match &layers {
                    Some(layers) => layers.encode(sampling, q, speed)?,
                    None => p.encode_heif(dst, sampling, q, speed)?,
                };
                if self.raster_candidate(p, dst, bytes, method, false)? {
                    hi = q;
                } else {
                    lo = q;
                }
                if hi - lo <= 1 {
                    break;
                }
                q = if hi == 101 && step + 2 == attempts {
                    100
                } else if lo == 78 && hi == 101 {
                    88
                } else {
                    lo + (hi - lo) / 2
                };
            }
        }
        if layers.is_none() && (self.best.is_none() && self.limit == usize::MAX || area <= 65536) {
            exact(self, p.encode_heif(dst, Lossless, 100, Fast)?)?;
        }
        Ok(())
    }

    fn raster_candidate(
        &mut self,
        p: &Raster,
        dst: Format,
        bytes: Vec<u8>,
        method: &'static str,
        lossless: bool,
    ) -> Result<bool> {
        if bytes.len() >= self.limit {
            return Ok(true);
        }
        let q = Raster::decode(&bytes, dst, Source::Local)?;
        ensure!(
            (p.width, p.height, p.orientation()) == (q.width, q.height, q.orientation())
                && p.icc == q.icc,
            "尺寸、方向或色彩配置校验未通过"
        );
        let mut pixels = 0..p.width as usize * p.height as usize;
        let score = if lossless {
            ensure!(pixels.all(|i| p.pixel(i) == q.pixel(i)), "无损校验未通过");
            Some(100.)
        } else {
            let Some(s) = assess(self.mode, p.width, p.height, |i| p.pixel(i), |i| q.pixel(i))?
            else {
                return Ok(false);
            };
            Some(s)
        };
        self.consider(bytes, method, score);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Target;

    // Re-read files written by a batch, pairing each source with a uniquely
    // named result. The two directories must have matching stems.
    #[test]
    #[ignore = "set TUQING_ORIGINALS and TUQING_OUTPUTS to matching image folders"]
    fn verify_exports() -> Result<()> {
        use std::{env, fs, path::Path};
        let files = |var: &str| -> Result<std::collections::BTreeMap<_, _>> {
            let mut files = std::collections::BTreeMap::new();
            for entry in fs::read_dir(env::var_os(var).context("missing image directory")?)? {
                let path = entry?.path();
                if path.is_file() && Format::from_path(&path).is_some() {
                    let key = path.file_stem().unwrap().to_owned();
                    ensure!(files.insert(key, path).is_none(), "ambiguous image name");
                }
            }
            Ok(files)
        };
        let sources = files("TUQING_ORIGINALS")?;
        let results = files("TUQING_OUTPUTS")?;
        ensure!(
            !sources.is_empty() && sources.keys().eq(results.keys()),
            "batch mismatch"
        );
        let read = |path: &Path| -> Result<Raster> {
            let fmt = Format::from_path(path).unwrap();
            load(&fs::read(path)?, fmt, Mode::Balanced, Source::Local)?.convert(Format::Webp)
        };
        for (key, src) in sources {
            let dest = &results[&key];
            let (a, b) = (read(&src)?, read(dest)?);
            ensure!(
                (a.width, a.height, &a.icc) == (b.width, b.height, &b.icc),
                "geometry or ICC changed: {key:?}"
            );
            let score = assess(
                Mode::Balanced,
                a.width,
                a.height,
                |i| a.pixel(i),
                |i| b.pixel(i),
            )?
            .with_context(|| format!("quality or alpha failed: {key:?}"))?;
            if Format::from_path(dest) == Some(Format::Svg) {
                assert_eq!(a.pixels, b.pixels);
            }
            println!("verified\t{}\t{score:.5}", key.to_string_lossy());
        }
        Ok(())
    }

    #[test]
    fn rgba_export_matches_all_exif_orientations() -> Result<()> {
        let image = RgbaImage::from_fn(5, 3, |x, y| {
            image::Rgba([x as u8, y as u8, 17, (x + 5 * y) as u8])
        });
        for tag in 1..=8 {
            let mut exif =
                b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0".to_vec();
            exif[18] = tag;
            let source = Raster {
                width: image.width(),
                height: image.height(),
                color: ColorType::Rgba8,
                pixels: image.as_raw().clone(),
                exif: Some(exif),
                xmp: None,
                icc: None,
            };
            let out = source.convert(Format::Webp)?;
            let mut expected = image::DynamicImage::ImageRgba8(image.clone());
            expected.apply_orientation(Orientation::from_exif(tag).unwrap());
            assert_eq!(
                out.display_dimensions(),
                (expected.width(), expected.height())
            );
            assert_eq!(out.pixels, expected.into_rgba8().into_raw(), "EXIF {tag}");
        }
        Ok(())
    }

    #[test]
    fn smart_selects_the_smallest_valid_single_generation_export() -> Result<()> {
        let bytes = include_bytes!("../../assets/yangmei-96.png");
        for mode in [Mode::Balanced, Mode::Lossless] {
            let (format, out) = Source::Local.export(bytes, Format::Png, mode, Target::Smart)?;
            let mut candidates = Vec::new();
            for dst in [Format::Png, Format::Webp, Format::Avif] {
                let result = process(bytes, Format::Png, mode, dst, Source::Local)?;
                candidates.push((dst, result.bytes));
            }
            let (expected, smallest) = candidates.iter().min_by_key(|(_, b)| b.len()).unwrap();
            assert_eq!(format, *expected);
            assert_eq!(&out.bytes, smallest);
            assert!(out.bytes.len() <= bytes.len());
            let src = load(bytes, Format::Png, mode, Source::Local)?;
            let dst = load(&out.bytes, format, mode, Source::Local)?;
            assert_eq!(src.display_dimensions(), dst.display_dimensions());
            for i in 0..(src.width * src.height) as usize {
                assert_eq!(src.pixel(i)[3], dst.pixel(i)[3]);
                if mode == Mode::Lossless {
                    assert_eq!(src.pixel(i), dst.pixel(i));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn smart_preserves_vectors_and_rejects_invalid_files() -> Result<()> {
        let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><circle r="10"/></svg>"#;
        let (fmt, out) = Source::Upload.export(svg, Format::Svg, Mode::Balanced, Target::Smart)?;
        assert_eq!(fmt, Format::Svg);
        assert!(out.bytes.len() <= svg.len());
        assert!(
            Source::Local
                .export(b"bad", Format::Jpeg, Mode::Lossless, Target::Smart)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn avif_preserves_every_alpha_value_while_compressing_rgb() -> Result<()> {
        let pixels: Vec<_> = (0..129 * 95)
            .flat_map(|i| {
                [
                    (i % 129 * 2) as u8,
                    (i / 129 * 2) as u8,
                    65,
                    (i % 256) as u8,
                ]
            })
            .collect();
        let mut bytes = vec![];
        let mut enc = png::Encoder::new(&mut bytes, 129, 95);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header()?.write_image_data(&pixels)?;
        let exact = process(
            &bytes,
            Format::Png,
            Mode::Lossless,
            Format::Avif,
            Source::Local,
        )?;
        let out = process(&bytes, Format::Png, Mode::High, Format::Avif, Source::Local)?;
        assert!(out.bytes.len() < exact.bytes.len());
        assert!(out.score.unwrap() >= Mode::High.min_score());
        let decoded = Raster::decode(&out.bytes, Format::Avif, Source::Local)?;
        assert_eq!((decoded.width, decoded.height), (129, 95));
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .all(|(i, src)| src[3] == decoded.pixel(i)[3])
        );
        Ok(())
    }
    #[test]
    fn subsampling_candidates_are_distinct_even_at_high_quality() -> Result<()> {
        let raster = Raster {
            width: 64,
            height: 64,
            pixels: vec![128; 64 * 64 * 3],
            color: ColorType::Rgb8,
            exif: None,
            icc: None,
            xmp: None,
        };
        assert_ne!(
            raster.encode_jpeg(95, true)?,
            raster.encode_jpeg(95, false)?
        );
        Ok(())
    }
    #[test]
    fn rejects_unsafe_or_oversized_svg_exports() {
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///test.png"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12000" height="12000"><rect width="10" height="10"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>"#,
        ] {
            assert!(
                process(
                    svg.as_bytes(),
                    Format::Svg,
                    Mode::High,
                    Format::Png,
                    Source::Upload
                )
                .is_err()
            );
        }
    }
    #[test]
    fn protects_small_details_even_in_last_partial_tile() -> Result<()> {
        let white = |_| [255; 4];
        assert!(
            assess(Mode::Extreme, 513, 64, white, |i| if i == 512 {
                [0, 0, 0, 255]
            } else {
                white(i)
            })?
            .is_none()
        );
        assert!(assess(Mode::Extreme, 32, 32, white, |_| [255, 255, 255, 254])?.is_none());
        assert_eq!(assess(Mode::Extreme, 32, 32, white, white)?, Some(100.));
        Ok(())
    }
}

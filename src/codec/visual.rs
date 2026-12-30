//! Candidate selection for visual compression and explicit format conversions.
use super::{Compressed, Format, Mode, Picture, decode, jpeg_webp::Raster};
use anyhow::{Context, Result, ensure};
use fast_ssim2::{PixelFormat, PixelView, compute_ssimulacra2};
use image::{ColorType, DynamicImage, RgbaImage, metadata::Orientation};
use imagequant::RGBA;

const MIN_SCORE: f64 = 90.;
const TILE: usize = 512;

fn composite(pixel: [u8; 4], bg: u8) -> [u8; 3] {
    let [r, g, b, a] = pixel;
    let a = u32::from(a);
    [r, g, b].map(|v| ((u32::from(v) * a + u32::from(bg) * (255 - a) + 127) / 255) as u8)
}

// Bound metric memory. Every pixel participates, including partial tiles at the edges.
// A high average over a mostly flat screenshot must not conceal a damaged glyph.
fn assess(
    w: u32,
    h: u32,
    a: impl Fn(usize) -> [u8; 4],
    b: impl Fn(usize) -> [u8; 4],
) -> Result<Option<f64>> {
    let (w, h) = (w as usize, h as usize);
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
                            if delta > 48 {
                                return Ok(None);
                            }
                            errors[(i - x) / 16] += delta * delta;
                        }
                        left.extend(p);
                        right.extend(q);
                    }
                    for (k, sum) in errors.iter().enumerate().take(tw.div_ceil(16)) {
                        if *sum > (tw - 16 * k).min(16) as u32 * 3 * 10 * 10 {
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
                if !score.is_finite() || score < MIN_SCORE {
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
        let original = source.context("此格式无法达到视觉质量要求，请换用 PNG、WebP 或智能压缩")?;
        Ok(Compressed {
            bytes: original.to_vec(),
            width: self.width,
            height: self.height,
            method: "保留原图",
            score: None,
        })
    }
}

pub(super) fn process(bytes: &[u8], src: Format, mode: Mode, dst: Format) -> Result<Compressed> {
    ensure!(dst != Format::Svg, "位图不能直接转换成矢量图");
    ensure!(
        dst != Format::Jpeg || mode != Mode::Lossless,
        "JPEG 不支持像素无损，请更换输出格式或压缩模式"
    );
    let original = (src == dst).then_some(bytes);
    let mut search = Search {
        best: None,
        limit: original.map_or(usize::MAX, <[u8]>::len),
        width: 0,
        height: 0,
        mode,
    };
    if src == Format::Png && dst == Format::Png {
        search.png(&decode(bytes)?)?;
    } else {
        let mut image = match src {
            Format::Svg => super::svg::rasterize(bytes)?,
            Format::Png => {
                let p = decode(bytes)?;
                p.check_export_color()?;
                Raster {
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
                }
            }
            _ => Raster::decode(bytes, src)?,
        };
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

impl Raster {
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
            self.pixels = (0..(self.width * self.height) as usize)
                .flat_map(|i| self.pixel(i))
                .collect();
            self.color = ColorType::Rgba8;
        }
        if orientation != Orientation::NoTransforms {
            let mut rgba = DynamicImage::ImageRgba8(
                RgbaImage::from_raw(self.width, self.height, self.pixels)
                    .context("图片数据不完整")?,
            );
            rgba.apply_orientation(orientation);
            self.width = rgba.width();
            self.height = rgba.height();
            self.pixels = rgba.into_rgba8().into_raw();
        }
        if dst == Format::Jpeg || self.pixels.chunks_exact(4).all(|p| p[3] == 255) {
            self.pixels = self
                .pixels
                .chunks_exact(4)
                .flat_map(|p| composite([p[0], p[1], p[2], p[3]], 255))
                .collect();
            self.color = ColorType::Rgb8;
        }
        Ok(self)
    }

    fn into_picture(self) -> Picture {
        let mut info = png::Info::with_size(self.width, self.height);
        info.icc_profile = self.icc.clone().map(Into::into);
        let pixels = (0..(self.width * self.height) as usize)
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
        let mut exact = p.predict(0, false)?;
        if let Some(palette) = p.exact_palette()?
            && palette.len() < exact.len()
        {
            exact = palette
        }
        let mut options = oxipng::Options::from_preset(2);
        options.grayscale_reduction = p.info.icc_profile.is_none();
        let optimized = oxipng::optimize_from_memory(&exact, &options).unwrap_or(exact);
        self.png_candidate(p, optimized, "PNG 无损优化", true)?;
        if self.mode == Mode::Lossless {
            return Ok(());
        }
        if self.mode == Mode::Visual {
            for tol in [1, 2, 3] {
                if !self.png_candidate(p, p.predict(tol, false)?, "PNG 真彩预测", false)? {
                    break;
                }
            }
            if !p.grayscale && self.limit > p.pixels.len() / 4 {
                for (colors, dither) in [(256, 0.5), (128, 0.)] {
                    if let Ok(buf) = p.quantize(colors, false, dither) {
                        self.png_candidate(p, buf, "PNG 调色板", false)?;
                    } else {
                        break;
                    }
                }
            }
        } else {
            let (buf, method) = p.compress(self.limit, self.mode)?;
            self.png_candidate(p, buf, method, false)?;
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
        } else if self.mode == Mode::Visual {
            let rgba = |p: RGBA| [p.r, p.g, p.b, p.a];
            let Some(s) = assess(p.w, p.h, |i| rgba(p.pixels[i]), |i| rgba(q.pixels[i]))? else {
                return Ok(false);
            };
            Some(s)
        } else {
            None
        };
        self.consider(bytes, method, score);
        Ok(true)
    }

    fn raster(&mut self, p: &Raster, dst: Format) -> Result<()> {
        (self.width, self.height) = if p.orientation().to_exif() >= 5 {
            (p.height, p.width)
        } else {
            (p.width, p.height)
        };
        if dst == Format::Webp {
            let exact = p.webp(None, 100, true)?;
            let competitive = exact.len() / 2 <= self.limit;
            self.raster_candidate(p, dst, exact, "WebP 像素无损", true)?;
            if self.mode == Mode::Lossless {
                return Ok(());
            }
            if self.mode == Mode::Visual {
                // Large photographic input often costs far more in VP8L than VP8.
                let levels: &[i32] = if competitive { &[85, 65] } else { &[75] };
                for &near in levels {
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
                self.raster_candidate(p, dst, p.webp(Some(q), 100, true)?, "WebP 感知压缩", false)
            }
        };
        if mode == Mode::Visual {
            // Refine the boundary in at most five attempts per sampling strategy.
            for full in [true, false] {
                if !full && (dst != Format::Jpeg || p.color == ColorType::L8) {
                    break;
                }
                let (mut lo, mut hi) = (68u8, 100u8);
                let mut q = if full { 92 } else { 97 };
                for _ in 0..5 {
                    if encode(q, full)? {
                        hi = q - 1
                    } else {
                        if !full && q == 97 {
                            break;
                        }
                        lo = q + 1
                    }
                    if lo > hi {
                        break;
                    }
                    q = lo + (hi - lo).div_ceil(2);
                }
            }
        } else {
            let smart = mode == Mode::Smart;
            let q = match (dst, smart) {
                (Format::Jpeg, true) => 88,
                (Format::Jpeg, false) => 70,
                (_, true) => 84,
                _ => 65,
            };
            encode(q, smart)?;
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
        let q = Raster::decode(&bytes, dst)?;
        ensure!(
            (p.width, p.height, p.orientation()) == (q.width, q.height, q.orientation())
                && p.icc == q.icc,
            "尺寸、方向或色彩配置校验未通过"
        );
        let pixels = 0..(p.width * p.height) as usize;
        let score = if lossless {
            ensure!(
                pixels.into_iter().all(|i| p.pixel(i) == q.pixel(i)),
                "无损校验未通过"
            );
            Some(100.)
        } else if self.mode == Mode::Visual {
            let Some(s) = assess(p.width, p.height, |i| p.pixel(i), |i| q.pixel(i))? else {
                return Ok(false);
            };
            Some(s)
        } else {
            ensure!(
                pixels.into_iter().all(|i| p.pixel(i)[3] == q.pixel(i)[3]),
                "透明度校验未通过"
            );
            None
        };
        self.consider(bytes, method, score);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            assert!(process(svg.as_bytes(), Format::Svg, Mode::Visual, Format::Png).is_err());
        }
    }
    #[test]
    fn protects_small_details_even_in_last_partial_tile() -> Result<()> {
        let white = |_| [255; 4];
        assert!(
            assess(513, 64, white, |i| if i == 512 {
                [0, 0, 0, 255]
            } else {
                white(i)
            })?
            .is_none()
        );
        assert!(assess(32, 32, white, |_| [255, 255, 255, 254])?.is_none());
        assert_eq!(assess(32, 32, white, white)?, Some(100.));
        Ok(())
    }
}

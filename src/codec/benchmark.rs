//! Offline comparison using the same source files for all three quality targets.
use super::*;
use fast_ssim2::{PixelFormat, PixelView, compute_ssimulacra2};
use std::{fs, time::Instant};

fn rgba(bytes: &[u8], format: Format) -> Result<image::RgbaImage> {
    if format.is_heif() {
        let image = heif::decode(bytes, format, Source::Local, false)?;
        return image::RgbaImage::from_raw(image.width, image.height, image.pixels)
            .ok_or_else(|| anyhow::anyhow!("图片数据不完整"));
    }
    if format != Format::Png {
        return Ok(image::load_from_memory(bytes)?.into_rgba8());
    }
    let p = decode(bytes)?;
    Ok(image::RgbaImage::from_fn(p.w, p.h, |x, y| {
        let v = p.pixels[(y * p.w + x) as usize];
        image::Rgba([v.r, v.g, v.b, v.a])
    }))
}

#[test]
#[ignore = "set TUQING_BENCH_DIR to a directory of raster images"]
fn compare_modes() -> Result<()> {
    let path = std::env::var_os("TUQING_BENCH_DIR").expect("TUQING_BENCH_DIR");
    println!("file\tmode\tbytes\toutput\tms\tworst_tile\tmethod");
    let mut files = fs::read_dir(path)?
        .map(|f| f.map(|d| d.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort();
    for file in files.into_iter().filter(|f| f.is_file()) {
        let Some(fmt) = Format::from_path(&file).filter(|f| *f != Format::Svg) else {
            continue;
        };
        let bytes = fs::read(&file)?;
        let src = rgba(&bytes, fmt)?;
        let mut previous = bytes.len();
        for (label, mode) in [
            ("high", Mode::High),
            ("balanced", Mode::Balanced),
            ("extreme", Mode::Extreme),
        ] {
            let start = Instant::now();
            let out = process(&bytes, fmt, mode, None)?;
            let elapsed = start.elapsed().as_millis();
            let output = if out.bytes.len() < bytes.len() {
                &out.bytes
            } else {
                &bytes
            };
            let dst = rgba(output, fmt)?;
            assert_eq!(src.dimensions(), dst.dimensions());
            let mut min = 100f64;
            for y in (0..src.height()).step_by(512) {
                for x in (0..src.width()).step_by(512) {
                    let w = 512.min(src.width() - x);
                    let h = 512.min(src.height() - y);
                    for bg in [0u32, 255] {
                        let flatten =
                            |img: &image::RgbaImage| {
                                image::RgbImage::from_fn(w, h, |i, j| {
                                    let [r, g, b, a] = img[(x + i, y + j)].0;
                                    let a = a as u32;
                                    image::Rgb([r, g, b].map(|v| {
                                        ((v as u32 * a + bg * (255 - a) + 127) / 255) as u8
                                    }))
                                })
                            };
                        let (l, r) = (flatten(&src), flatten(&dst));
                        let a = PixelView::new(&l, w, h, w as usize * 3, PixelFormat::RGB8_SRGB)?;
                        let b = PixelView::new(&r, w, h, w as usize * 3, PixelFormat::RGB8_SRGB)?;
                        min = min.min(compute_ssimulacra2(&a, &b)?);
                    }
                }
            }
            println!(
                "{}\t{label}\t{}\t{}\t{elapsed}\t{min:.2}\t{}",
                file.file_name().unwrap().to_string_lossy(),
                bytes.len(),
                output.len(),
                out.method
            );
            assert!(min >= mode.min_score());
            assert!(src.pixels().zip(dst.pixels()).all(|(a, b)| a[3] == b[3]));
            assert!(out.bytes.len() <= previous, "{} {label}", file.display());
            previous = out.bytes.len();
        }
    }
    Ok(())
}

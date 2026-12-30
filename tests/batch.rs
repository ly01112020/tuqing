use std::{fs, process::Command};

#[test]
fn mixed_heif_directory_compresses_and_converts_without_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let subdir = dir.path().join("相册");
    fs::create_dir(&subdir).unwrap();
    let pixels: Vec<_> = (0..96 * 64)
        .flat_map(|i| [(i % 255) as u8, (i % 96 * 2) as u8, 78])
        .collect();
    let options = heifer::EncodeOptions::new().with_format(heifer::EncodeFormat::Lossless);
    for (ext, codec) in [
        ("HEIC", heifer::EncodeCodec::Hevc),
        ("heif", heifer::EncodeCodec::Hevc),
        ("AvIf", heifer::EncodeCodec::Av1),
    ] {
        let mut bytes = heifer::encode_rgb8(96, 64, &pixels, &options.with_codec(codec)).unwrap();
        // A valid free-space box ensures a smaller same-format result is possible.
        bytes.extend_from_slice(&65536u32.to_be_bytes());
        bytes.extend_from_slice(b"free");
        bytes.resize(bytes.len() + 65528, 0);
        fs::write(subdir.join(format!("封面.{ext}")), bytes).unwrap();
    }
    let batch = |flags: &[&str]| {
        let status = Command::new(env!("CARGO_BIN_EXE_tuqing"))
            .arg("--batch")
            .args(flags)
            .arg(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
    };
    batch(&[]);
    let saved = dir.path().join("已压缩/相册");
    for ext in ["heic", "heif", "avif"] {
        let result = fs::read(saved.join(format!("封面.{ext}"))).unwrap();
        assert!(result.len() < 65536);
        let info = heifer::read_info(&result).unwrap();
        assert_eq!((info.width, info.height), (96, 64));
    }
    batch(&["--to", "png"]);
    for suffix in ["", " (2)", " (3)"] {
        let png = fs::read(saved.join(format!("封面{suffix}.png"))).unwrap();
        assert_eq!(image::guess_format(&png).unwrap(), image::ImageFormat::Png);
    }
    assert_eq!(fs::read_dir(subdir).unwrap().count(), 3);
    assert!(!dir.path().join("已压缩/已压缩").exists());
}

#[test]
fn jfif_batch_defaults_to_balanced_and_accepts_all_modes() {
    let dir = tempfile::tempdir().unwrap();
    let mut jpeg = Vec::new();
    let pixels: Vec<_> = (0..64 * 64 * 3).map(|i| (i % 241) as u8).collect();
    jpeg_encoder::Encoder::new(&mut jpeg, 96)
        .encode(&pixels, 64, 64, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    let convert = |name: &str, flags: &[&str]| {
        let input = dir.path().join(format!("{name}.JFIF"));
        fs::write(&input, &jpeg).unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_tuqing"))
            .args(["--batch", "--to", "webp"])
            .args(flags)
            .arg(&input)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(fs::read(&input).unwrap(), jpeg);
        let output = fs::read(dir.path().join(format!("已压缩/{name}.webp"))).unwrap();
        let img = image::load_from_memory(&output).unwrap();
        assert_eq!((img.width(), img.height()), (64, 64));
        output
    };
    assert_eq!(convert("默认", &[]), convert("均衡", &["--balanced"]));
    for mode in ["--high", "--extreme", "--lossless"] {
        convert(mode, &[mode]);
    }
}

#[test]
fn output_flag_keeps_first_path_and_accepts_other_flags() {
    for args in [["--visual", "--to", "jpg"], ["--to", "jpg", "--visual"]] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = include_bytes!("../assets/yangmei-96.png");
        fs::write(dir.path().join("杨梅.png"), bytes).unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_tuqing"))
            .current_dir(dir.path())
            .arg("--batch")
            .args(args)
            .arg("杨梅.png")
            .status()
            .unwrap();
        assert!(status.success());
        let jpeg = fs::read(dir.path().join("已压缩/杨梅.jpg")).unwrap();
        assert_eq!(
            image::guess_format(&jpeg).unwrap(),
            image::ImageFormat::Jpeg
        );
        assert_eq!(fs::read(dir.path().join("杨梅.png")).unwrap(), bytes);
    }
}

#[test]
fn smart_batch_matches_the_smallest_export_and_keeps_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = include_bytes!("../assets/yangmei-96.png");
    let run = |target: &str| {
        let folder = dir.path().join(target);
        fs::create_dir(&folder).unwrap();
        let src = folder.join("封面.png");
        fs::write(&src, bytes).unwrap();
        assert!(
            Command::new(env!("CARGO_BIN_EXE_tuqing"))
                .args(["--batch", "--to", target])
                .arg(&folder)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(fs::read(&src).unwrap(), bytes);
        let out = folder.join("已压缩");
        let file = if out.exists() {
            fs::read_dir(out).unwrap().next().unwrap().unwrap().path()
        } else {
            src
        };
        (
            file.extension().unwrap().to_owned(),
            fs::read(file).unwrap(),
        )
    };
    let expected = ["original", "webp", "avif"]
        .map(run)
        .into_iter()
        .min_by_key(|(_, b)| b.len())
        .unwrap();
    let actual = run("smart");
    assert_eq!(actual, expected);
    assert!(actual.1.len() <= bytes.len());
}

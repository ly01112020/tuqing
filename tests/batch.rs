use std::{fs, process::Command};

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

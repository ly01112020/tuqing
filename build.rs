use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/yangmei.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let dir = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
    let rc = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let script = out.join("yangmei.rc");
    let resource = out.join("yangmei.res");
    fs::write(&script, "101 ICON \"assets/yangmei.ico\"\r\n").unwrap();
    let result = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg(script)
        .status()
        .expect("需要 Windows SDK 的 rc.exe");
    assert!(result.success(), "无法编译杨梅图标");
    println!("cargo:rustc-link-arg={}", resource.display());
}

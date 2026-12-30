use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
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
    let version = env!("CARGO_PKG_VERSION");
    let fields = version.replace('.', ",");
    fs::write(
        &script,
        format!(
            r#"
#pragma code_page(65001)
101 ICON "assets/yangmei.ico"
1 VERSIONINFO
FILEVERSION {fields},0
PRODUCTVERSION {fields},0
FILEOS 0x40004
FILETYPE 1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "080404B0"
        BEGIN
            VALUE "FileDescription", "图轻"
            VALUE "FileVersion", "{version}"
            VALUE "OriginalFilename", "tuqing.exe"
            VALUE "ProductName", "图轻"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0804, 1200
    END
END
"#
        ),
    )
    .unwrap();
    let result = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg(script)
        .status()
        .expect("需要 Windows SDK 的 rc.exe");
    assert!(result.success(), "无法编译杨梅图标");
    println!("cargo:rustc-link-arg={}", resource.display());
}

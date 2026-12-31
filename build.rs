//! Puts the app icon, version information and manifest (modern controls, DPI
//! awareness) into mcut.exe. Needs a resource compiler: the Windows SDK's rc.exe, or
//! llvm-rc. Without one the build still works, just without them.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/mcut.ico");
    println!("cargo:rerun-if-changed=assets/mcut.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let ver = env!("CARGO_PKG_VERSION");
    let nums: Vec<u32> = ver.split('.').map(|p| p.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(4).collect();
    let commas = nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    // rc wants forward slashes or doubled backslashes in paths.
    let esc = |p: &Path| p.display().to_string().replace(std::path::MAIN_SEPARATOR, "/");
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "mCut video editor"
      VALUE "ProductName", "mCut"
      VALUE "FileVersion", "{ver}"
      VALUE "ProductVersion", "{ver}"
      VALUE "OriginalFilename", "mcut.exe"
      VALUE "InternalName", "mcut"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = esc(&assets.join("mcut.ico")),
        manifest = esc(&out.join("mcut.manifest")),
    );
    // (the manifest has the same version)
    let manifest = std::fs::read_to_string(assets.join("mcut.manifest")).unwrap().replace("{VERSION}", &commas.replace(',', "."));
    std::fs::write(out.join("mcut.manifest"), manifest).unwrap();
    let rc_path = out.join("mcut.rc");
    let res_path = out.join("mcut.res");
    std::fs::write(&rc_path, rc).unwrap();
    let Some(compiler) = find_rc() else {
        println!("cargo:warning=no resource compiler found: mcut.exe gets no icon / version info");
        return;
    };
    let ok = Command::new(&compiler).arg("/nologo").arg("/fo").arg(&res_path).arg(&rc_path).status().map(|s| s.success()).unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        println!("cargo:warning=resource compiler failed: mcut.exe gets no icon / version info");
    }
}

/// rc.exe from the newest Windows 10/11 SDK, else llvm-rc.
fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RC") {
        return Some(PathBuf::from(p));
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut vers: Vec<PathBuf> = std::fs::read_dir(kits).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("x64").join("rc.exe").exists()).collect();
    vers.sort();
    if let Some(v) = vers.pop() {
        return Some(v.join("x64").join("rc.exe"));
    }
    let llvm = Path::new(r"C:\Program Files\LLVM\bin\llvm-rc.exe");
    llvm.exists().then(|| llvm.to_path_buf())
}

//! Build script:
//! - On Windows: embeds app icon, version info, and manifest via rc.exe / llvm-rc.
//! - On macOS: compiles native Objective-C bridges (`src/mac/*.m`) with Apple clang
//!   and links Apple system frameworks (Metal, AVFoundation, VideoToolbox, CoreAudio,
//!   CoreText, Cocoa, etc.).

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match target_os.as_str() {
        "windows" => build_windows(),
        "macos" => build_macos(),
        _ => {}
    }
}

fn build_macos() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let mac_dir = manifest_dir.join("src").join("mac");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed={}", mac_dir.display());

    let mut objs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&mac_dir) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "m" || x == "h"))
            .collect();
        files.sort();
        for p in &files {
            println!("cargo:rerun-if-changed={}", p.display());
        }
        for src in files.into_iter().filter(|p| p.extension().is_some_and(|x| x == "m")) {
            let stem = src.file_stem().unwrap().to_string_lossy();
            let obj = out_dir.join(format!("{stem}.o"));
            let status = Command::new("clang")
                .args([
                    "-fobjc-arc",
                    "-fmodules",
                    "-O2",
                    "-Wall",
                    "-Wno-unused-function",
                    "-mmacosx-version-min=13.0",
                    "-I",
                ])
                .arg(&mac_dir)
                .arg("-c")
                .arg(&src)
                .arg("-o")
                .arg(&obj)
                .status()
                .expect("failed to invoke clang for Objective-C bridge");
            assert!(status.success(), "clang failed compiling {}", src.display());
            objs.push(obj);
        }
    }

    if !objs.is_empty() {
        let lib = out_dir.join("libmcut_mac.a");
        let _ = std::fs::remove_file(&lib);
        let mut ar = Command::new("ar");
        ar.arg("rcs").arg(&lib);
        for obj in &objs {
            ar.arg(obj);
        }
        let status = ar.status().expect("failed to invoke ar");
        assert!(status.success(), "ar failed creating libmcut_mac.a");
        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=mcut_mac");
    }

    for fw in [
        "Cocoa",
        "Foundation",
        "QuartzCore",
        "Metal",
        "CoreGraphics",
        "CoreText",
        "CoreVideo",
        "CoreMedia",
        "AVFoundation",
        "VideoToolbox",
        "AudioToolbox",
        "CoreAudio",
        "ImageIO",
        "UniformTypeIdentifiers",
    ] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
    println!("cargo:rustc-link-lib=objc");
}

fn build_windows() {
    println!("cargo:rerun-if-changed=assets/mcut.ico");
    println!("cargo:rerun-if-changed=assets/mcut.manifest");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let ver = env!("CARGO_PKG_VERSION");
    let nums: Vec<u32> = ver.split('.').map(|p| p.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(4).collect();
    let commas = nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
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

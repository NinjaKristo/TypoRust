//! Embeds assets/icon.ico into TypoRust.exe (Explorer, taskbar, shortcuts)
//! using the Windows SDK's rc.exe. If rc.exe is not found the build still
//! succeeds, just without the file icon (the window icon is set at runtime).

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe (Windows SDK) not found; TypoRust.exe will have no file icon");
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("assets").join("icon.ico");
    let rc_file = out.join("TypoRust.rc");
    std::fs::write(&rc_file, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "\\\\"))).unwrap();
    let res = out.join("TypoRust.res");
    let ok = std::process::Command::new(rc).arg("/nologo").arg("/fo").arg(&res).arg(&rc_file).status().map(|s| s.success()).unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    } else {
        println!("cargo:warning=rc.exe failed; TypoRust.exe will have no file icon");
    }
}

fn find_rc() -> Option<std::path::PathBuf> {
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let roots = [std::env::var("ProgramFiles(x86)").unwrap_or_default(), std::env::var("ProgramFiles").unwrap_or_default()];
    let mut best: Option<std::path::PathBuf> = None;
    for root in roots.iter().filter(|r| !r.is_empty()) {
        let bin = std::path::Path::new(root).join("Windows Kits").join("10").join("bin");
        let Ok(rd) = std::fs::read_dir(&bin) else { continue };
        let mut vers: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.join(arch).join("rc.exe").is_file()).collect();
        vers.sort();
        if let Some(v) = vers.pop() {
            best = Some(v.join(arch).join("rc.exe"));
        }
    }
    best
}

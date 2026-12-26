//! Embed the Plumark ICO as a Win32 RT_ICON resource so `Plumark.exe` shows the app icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../assets/icons/plumark.ico");
    if !cfg!(target_os = "windows") {
        return;
    }
    let Some(rc) = find_resource_compiler() else {
        println!("cargo:warning=rc.exe not found; Plumark.exe will keep the default icon");
        return;
    };
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../assets/icons/plumark.ico")
        .canonicalize()
        .expect("plumark.ico must exist");
    let icon_path = icon.to_string_lossy().replace('\\', "/");
    let rc_src = format!("{out}/plumark.rc");
    let res_path = format!("{out}/plumark.res");
    std::fs::write(&rc_src, format!("1 ICON \"{icon_path}\"\n")).expect("write resource script");
    let status = std::process::Command::new(rc)
        .args(["/nologo", &format!("/fo{res_path}"), &rc_src])
        .status()
        .expect("invoke rc.exe");
    assert!(
        status.success(),
        "rc.exe failed to compile the icon resource"
    );
    println!("cargo:rustc-link-arg={res_path}");
}

/// Locate the Windows SDK resource compiler without requiring an extra crate.
fn find_resource_compiler() -> Option<std::path::PathBuf> {
    let kits = std::env::var("ProgramFiles(x86)")
        .ok()
        .map(|root| std::path::PathBuf::from(root).join("Windows Kits/10/bin"))?;
    let mut entries: Vec<_> = std::fs::read_dir(&kits)
        .ok()?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries.iter().rev() {
        for arch in ["x64", "x86"] {
            let candidate = entry.path().join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

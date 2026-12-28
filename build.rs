use std::{env, fs, path::Path};

/// WinRust's programs for the swaps, from the folder in SAVEMEM_PARTS (see parts/build.ps1). Without it SaveMem offers no swaps.
fn parts() {
    println!("cargo:rerun-if-env-changed=SAVEMEM_PARTS");
    let mut list = String::new();
    if let Some(dir) = env::var_os("SAVEMEM_PARTS") {
        for exe in ["rs.exe", "rs-launcher.exe", "topbar.exe", "reshell.exe", "rust-explorer.exe", "rs-shell.exe"] {
            let p = fs::canonicalize(Path::new(&dir).join(exe)).unwrap_or_else(|e| panic!("SAVEMEM_PARTS: {exe}: {e}"));
            println!("cargo:rerun-if-changed={}", p.display());
            list += &format!("({exe:?}, include_bytes!({p:?})),");
        }
    }
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("parts.rs"), format!("static PARTS: &[(&str, &[u8])] = &[{list}];")).unwrap();
}

fn main() {
    parts();
    slint_build::compile("ui/app.slint").unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("ProductName", "SaveMem").set("FileDescription", "SaveMem");
        r.compile().unwrap();
    }
}

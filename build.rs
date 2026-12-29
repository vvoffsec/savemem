use std::{env, fs, path::Path};

/// WinRust's programs for the swaps, from the folder in SAVEMEM_PARTS (see parts/build.ps1). SaveMem offers the swaps whose programs
/// are there, and none without the folder.
fn parts() {
    println!("cargo:rerun-if-env-changed=SAVEMEM_PARTS");
    let mut list = String::new();
    if let Some(dir) = env::var_os("SAVEMEM_PARTS") {
        for exe in ["rs.exe", "rs-launcher.exe", "topbar.exe", "reshell.exe", "rust-explorer.exe", "rs-shell.exe"] {
            let file = Path::new(&dir).join(exe);
            println!("cargo:rerun-if-changed={}", file.display());
            if let Ok(program) = fs::read(file) {
                let packed = Path::new(&env::var_os("OUT_DIR").unwrap()).join(exe).with_extension("packed");
                fs::write(&packed, miniz_oxide::deflate::compress_to_vec(&program, 9)).unwrap();
                list += &format!("({exe:?}, include_bytes!({packed:?})),");
            }
        }
        assert!(!list.is_empty(), "SAVEMEM_PARTS: there are no programs in this folder");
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

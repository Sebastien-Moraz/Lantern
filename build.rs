//! Locates libmpv: through pkg-config (`mpv-devel` package), or through the
//! MPV_LIB_DIR environment variable (directory containing libmpv.so).
fn main() {
    embed_shaders();
    embed_windows_resources();
    println!("cargo:rerun-if-env-changed=MPV_LIB_DIR");
    if let Ok(dir) = std::env::var("MPV_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
        return;
    }
    match std::process::Command::new("pkg-config").args(["--libs-only-L", "mpv"]).output() {
        Ok(out) if out.status.success() => {
            for flag in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                if let Some(dir) = flag.strip_prefix("-L") {
                    println!("cargo:rustc-link-search=native={dir}");
                }
            }
        }
        _ => println!(
            "cargo:warning=libmpv not found via pkg-config: install `mpv-devel` (Fedora) / `libmpv-dev` (Debian)"
        ),
    }
}

/// Generates `$OUT_DIR/embedded_shaders.rs`: the list of `shaders/*.glsl` files
/// embedded in the binary with `include_bytes!`.
fn embed_shaders() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> =
        std::fs::read_dir(&dir).map(|it| it.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e == "glsl"));
    files.sort();
    let mut out = String::from("pub static EMBEDDED: &[(&str, &[u8])] = &[\n");
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy();
        out += &format!("    ({name:?}, include_bytes!({:?})),\n", p.display().to_string());
    }
    out += "];\n";
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("embedded_shaders.rs");
    std::fs::write(dest, out).unwrap();
}

/// Windows: compiles `assets/windows/lantern.rc` (icon, manifest) and links it into the
/// executable. The manifest is required: without it Windows loads the old common
/// controls, which lack `TaskDialogIndirect`, and refuses to start the program.
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/windows");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-env-changed=WINDRES");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("lantern-resources.o");
    // llvm-mingw's resource compiler (see scripts/build-windows.sh), or $WINDRES
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let status = std::process::Command::new(&windres)
        .current_dir(&dir)
        .args(["--codepage", "65001", "lantern.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", out.display()),
        other => panic!("{windres} failed ({other:?}): the Windows manifest could not be embedded"),
    }
}

//! Trouve libmpv : via pkg-config (paquet `mpv-devel`), ou via la variable
//! d'environnement MPV_LIB_DIR (dossier contenant libmpv.so).
fn main() {
    embed_shaders();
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
            "cargo:warning=libmpv introuvable via pkg-config : installe `mpv-devel` (Fedora) / `libmpv-dev` (Debian)"
        ),
    }
}

/// Génère `$OUT_DIR/embedded_shaders.rs` : la liste des fichiers `shaders/*.glsl`
/// inclus dans le binaire avec `include_bytes!`.
fn embed_shaders() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|it| it.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();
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

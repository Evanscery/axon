//! Windows (MSVC) only. llama.cpp's helper library has model downloads in it (download.cpp,
//! hf-cache.cpp) that call cpp-httplib. llama-cpp-sys-4 builds cpp-httplib but does not
//! link it. GNU's linker never pulls those objects in, as nothing the app uses needs them.
//! MSVC's linker can pull them in for an inline function they share, and then needs
//! httplib. So the library is linked here, from llama-cpp-sys-4's build, which runs first
//! because this package names it directly.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    if std::env::var_os("CARGO_FEATURE_LLAMA").is_none() || !target.contains("windows-msvc") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    // target/<profile>/build/<this package>-<hash>/out → target/<profile>/build
    let Some(builds) = out.parent().and_then(Path::parent) else { return };
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(builds).into_iter().flatten().flatten() {
        if !entry.file_name().to_string_lossy().starts_with("llama-cpp-sys-4-") {
            continue;
        }
        let dir = entry.path().join("out").join("build").join("vendor").join("cpp-httplib");
        // Ninja puts it in the directory, Visual Studio's generator in one per configuration.
        let mut places = vec![dir.clone()];
        places.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()));
        for place in places {
            let lib = place.join("cpp-httplib.lib");
            if let Ok(modified) = std::fs::metadata(&lib).and_then(|m| m.modified()) {
                found.push((modified, place));
            }
        }
    }
    // The newest, should more than one build be lying around.
    match found.into_iter().max() {
        Some((_, place)) => {
            println!("cargo:rustc-link-search=native={}", place.display());
            println!("cargo:rustc-link-lib=static=cpp-httplib");
        }
        None => println!("cargo:warning=cpp-httplib.lib not found under {}; linking may fail", builds.display()),
    }
}

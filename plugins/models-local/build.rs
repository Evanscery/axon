//! Windows (MSVC) only. llama.cpp's helper library has model downloads in it (download.cpp,
//! hf-cache.cpp) that call cpp-httplib. llama-cpp-sys-4 builds cpp-httplib but does not
//! link it. GNU's linker never pulls those objects in, as nothing the app uses needs them.
//! MSVC's linker can pull them in for an inline function they share, and then needs
//! httplib. So the library is linked here, from llama-cpp-sys-4's build, which runs first
//! because this package names it directly.
//!
//! On Windows llama-cpp-sys-4 runs CMake in `%LOCALAPPDATA%\llcb\<hash of its OUT_DIR>`
//! (short paths for MSBuild). The hash is std's `DefaultHasher`, the same here as in its
//! build script; failing that, the newest build there is taken.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    if std::env::var_os("CARGO_FEATURE_LLAMA").is_none() || !target.contains("windows-msvc") {
        return;
    }
    let Some(base) = ["LOCALAPPDATA", "TEMP", "TMP"].iter().find_map(|v| std::env::var_os(v)).map(PathBuf::from) else {
        println!("cargo:warning=no LOCALAPPDATA: cpp-httplib not linked");
        return;
    };
    let builds = base.join("llcb");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    // llama-cpp-sys-4's OUT_DIR, in either layout of the build directory:
    // build/<package>-<hash>/out or build/<package>/<hash>/out.
    let mut theirs = Vec::new();
    for up in out.ancestors().filter(|p| p.file_name().is_some_and(|n| n == "build")).take(1) {
        for entry in std::fs::read_dir(up).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("llama-cpp-sys-4-") {
                theirs.push(entry.path().join("out"));
            } else if name == "llama-cpp-sys-4" {
                theirs.extend(std::fs::read_dir(entry.path()).into_iter().flatten().flatten().map(|e| e.path().join("out")));
            }
        }
    }
    let hashed: Vec<PathBuf> = theirs
        .iter()
        .map(|dir| {
            let mut hasher = DefaultHasher::new();
            dir.to_string_lossy().as_ref().hash(&mut hasher);
            builds.join(format!("{:08x}", hasher.finish() as u32))
        })
        .collect();
    let all: Vec<PathBuf> = std::fs::read_dir(&builds).into_iter().flatten().flatten().map(|e| e.path()).collect();

    let place = newest(&hashed).or_else(|| newest(&all));
    match place {
        Some(place) => {
            println!("cargo:rustc-link-search=native={}", place.display());
            println!("cargo:rustc-link-lib=static=cpp-httplib");
        }
        None => println!("cargo:warning=cpp-httplib.lib not found under {}; linking may fail", builds.display()),
    }
}

/// The directory holding the newest cpp-httplib.lib built in one of `roots`.
fn newest(roots: &[PathBuf]) -> Option<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    for root in roots {
        let dir = root.join("build").join("vendor").join("cpp-httplib");
        // Ninja puts it in the directory, Visual Studio's generator in one per configuration.
        let mut places = vec![dir.clone()];
        places.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()));
        for place in places {
            if let Ok(modified) = std::fs::metadata(place.join("cpp-httplib.lib")).and_then(|m| m.modified()) {
                found.push((modified, place));
            }
        }
    }
    found.into_iter().max().map(|(_, p)| p)
}

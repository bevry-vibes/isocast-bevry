//! Compile a small C shim against whisper.cpp's public header so the Rust
//! side never guesses struct layouts. The shared library is loaded at
//! runtime with dlopen (ISOCAST_WHISPER_LIB, ISOCAST_WHISPER_LIB_DIR, app
//! Frameworks, or common system/Homebrew paths), so binaries carry no
//! Homebrew dylib dependency. Without the header the crate still builds and
//! reports the Whisper backend as unavailable.

use std::path::PathBuf;
use std::process::Command;

fn find_file(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    for dir in dirs {
        for name in names {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn compile_ort_shim() {
    println!("cargo:rerun-if-changed=src/ort_shim.c");
    println!("cargo:rerun-if-changed=third_party/onnxruntime_c_api.h");
    println!("cargo:rerun-if-changed=third_party/onnxruntime_ep_c_api.h");
    println!("cargo:rerun-if-changed=third_party/onnxruntime_error_code.h");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let object = out.join("ort_shim.o");
    let archive = out.join("libisocast_ort_shim.a");
    let compiler = if cfg!(target_os = "macos") {
        std::ffi::OsString::from("/usr/bin/cc")
    } else {
        std::env::var_os("CC").unwrap_or_else(|| "cc".into())
    };
    let status = Command::new(compiler)
        .args([
            "-O2",
            "-fPIC",
            "-c",
            "src/ort_shim.c",
            "-I",
            "third_party",
            "-o",
        ])
        .arg(&object)
        .status();
    if status.is_ok_and(|s| s.success())
        && Command::new("ar")
            .arg("crs")
            .arg(&archive)
            .arg(&object)
            .status()
            .is_ok_and(|s| s.success())
    {
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static=isocast_ort_shim");
        if cfg!(target_os = "linux") {
            println!("cargo:rustc-link-lib=dylib=dl");
        }
    } else {
        println!(
            "cargo:warning=could not compile the ONNX Runtime shim; native TTS/translation will be unavailable"
        );
    }
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(isocast_has_whisper)");
    println!("cargo::rustc-check-cfg=cfg(isocast_no_whisper)");
    compile_ort_shim();
    println!("cargo:rerun-if-changed=src/whisper_shim.c");
    println!("cargo:rerun-if-env-changed=ISOCAST_WHISPER_INCLUDE");
    let env_dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let include_dirs: Vec<PathBuf> = env_dir("ISOCAST_WHISPER_INCLUDE")
        .into_iter()
        .chain([
            PathBuf::from("/opt/homebrew/include"),
            PathBuf::from("/usr/local/include"),
            PathBuf::from("/usr/include"),
        ])
        .collect();
    let Some(header) = find_file(&include_dirs, &["whisper.h"]) else {
        println!("cargo:rustc-cfg=isocast_no_whisper");
        return;
    };
    let include = header.parent().unwrap().to_path_buf();
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let shim = out.join("whisper_shim.o");
    let archive = out.join("libisocast_whisper_shim.a");
    // macOS's /usr/bin/cc adds the active SDK sysroot; calling the
    // toolchain clang directly can miss system headers.
    let compiler = if cfg!(target_os = "macos") {
        std::ffi::OsString::from("/usr/bin/cc")
    } else {
        std::env::var_os("CC").unwrap_or_else(|| "cc".into())
    };
    let status = Command::new(compiler)
        .args(["-O2", "-fPIC", "-c", "src/whisper_shim.c", "-I"])
        .arg(&include)
        .arg("-o")
        .arg(&shim)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        println!("cargo:rustc-cfg=isocast_no_whisper");
        return;
    }
    let status = Command::new("ar")
        .arg("crs")
        .arg(&archive)
        .arg(&shim)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        println!("cargo:rustc-cfg=isocast_no_whisper");
        return;
    }
    println!("cargo:rustc-cfg=isocast_has_whisper");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=isocast_whisper_shim");
    if cfg!(target_os = "linux") {
        println!("cargo:rustc-link-lib=dylib=dl");
    }
}

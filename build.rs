//! Links libvosk from third_party/ (see scripts/fetch-deps.*) and makes it findable at run time.
//!
//! The library is copied into OUT_DIR, which is the link search path: cargo puts search
//! paths inside the target directory on PATH / LD_LIBRARY_PATH for `cargo run` and
//! `cargo test`. It is also copied next to the built binaries (target/<profile>) so they
//! run on their own (Windows DLL lookup, Linux rpath $ORIGIN).

use std::path::{Path, PathBuf};

const VOSK_VERSION: &str = "0.3.45";

fn main() {
    sdk_tag();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let (dir, link_files, runtime_files): (String, &[&str], &[&str]) = match os.as_str() {
        "windows" => (
            format!("third_party/vosk-lib/vosk-win64-{VOSK_VERSION}"),
            &["libvosk.lib"],
            &["libvosk.dll", "libgcc_s_seh-1.dll", "libstdc++-6.dll", "libwinpthread-1.dll"],
        ),
        "linux" => (
            format!("third_party/vosk-lib/vosk-linux-x86_64-{VOSK_VERSION}"),
            &[],
            &["libvosk.so"],
        ),
        other => panic!("no libvosk set up for {other}"),
    };

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vosk = manifest.join(&dir);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={dir}");

    for file in link_files.iter().chain(runtime_files) {
        copy(&vosk.join(file), &out, &dir);
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    if os == "linux" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }

    let profile = std::env::var("PROFILE").unwrap();
    let target_dir = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join("target"));
    for file in runtime_files {
        copy(&vosk.join(file), &target_dir.join(&profile), &dir);
    }
}

fn copy(src: &Path, dir: &Path, vosk_dir: &str) {
    if !src.exists() {
        panic!("{} is missing: run scripts/fetch-deps (expects {vosk_dir})", src.display());
    }
    std::fs::create_dir_all(dir).expect("create library dir");
    let dest = dir.join(src.file_name().unwrap());
    // Skip an identical copy: a running binary keeps its DLL locked on Windows.
    let same = |a: &Path, b: &Path| {
        matches!((a.metadata(), b.metadata()), (Ok(x), Ok(y)) if x.len() == y.len())
    };
    if !same(src, &dest) {
        std::fs::copy(src, &dest).expect("copy vosk file");
    }
}

/// SC_SDK_TAG: the Star Citizen SDK tag pinned in Cargo.toml, shown in the admin page.
fn sdk_tag() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    let manifest = std::fs::read_to_string("Cargo.toml").expect("read Cargo.toml");
    let tag = manifest
        .lines()
        .find(|l| l.trim_start().starts_with("sc-telemetry-client"))
        .and_then(|l| l.split("tag = \"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .unwrap_or("inconnu");
    println!("cargo:rustc-env=SC_SDK_TAG={tag}");
}

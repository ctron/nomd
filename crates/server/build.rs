#[cfg(not(feature = "frontend"))]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}

#[cfg(feature = "frontend")]
fn main() {
    use std::{env, fs, path::PathBuf, process::Command};

    println!("cargo:rerun-if-changed=build.rs");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let prebuilt = root.join("dist");
    let dist = if prebuilt.join("index.html").is_file() {
        println!("cargo:rerun-if-changed=dist");
        prebuilt
    } else {
        let checkout = root.join("../frontend");
        let source = if checkout.join("Cargo.toml").is_file() {
            println!("cargo:rerun-if-changed=../../Cargo.toml");
            println!("cargo:rerun-if-changed=../../Cargo.lock");
            println!("cargo:rerun-if-changed=../common");
            for file in [
                "Cargo.toml",
                "Trunk.toml",
                "src",
                "index.html",
                "style.css",
                "favicon.svg",
            ] {
                println!("cargo:rerun-if-changed={}", checkout.join(file).display());
            }
            checkout
        } else {
            println!("cargo:rerun-if-changed=frontend.tar.gz");
            let source = out.join("frontend");
            if source.exists() {
                fs::remove_dir_all(&source).expect("clear previous frontend sources");
            }
            let file =
                fs::File::open(root.join("frontend.tar.gz")).expect("open packaged frontend");
            tar::Archive::new(flate2::read::GzDecoder::new(file))
                .unpack(&source)
                .expect("extract packaged frontend");
            source
        };

        let dist = out.join("dist");
        let status = Command::new("trunk")
            .current_dir(source)
            .args(["build", "--release", "--locked", "--dist"])
            .arg(&dist)
            // The nested Cargo build needs its own lock and targets WebAssembly.
            .env("CARGO_TARGET_DIR", out.join("wasm-target"))
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTFLAGS")
            .status()
            .expect("start Trunk (install trunk and the wasm32-unknown-unknown Rust target)");
        assert!(status.success(), "Trunk build failed: {status}");
        dist
    };

    assert!(
        dist.join("index.html").is_file(),
        "frontend is missing index.html"
    );
    let folder = dist.to_str().expect("frontend path must be UTF-8");
    fs::write(
        out.join("frontend.rs"),
        format!("#[derive(rust_embed::RustEmbed)]\n#[folder = {folder:?}]\nstruct Frontend;\n"),
    )
    .expect("write frontend embedding declaration");
}

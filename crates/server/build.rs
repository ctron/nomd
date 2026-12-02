// rust-embed needs the frontend output folder to exist at compile time.
// An empty folder yields a binary without UI (the API still works).
fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/dist");
    let _ = std::fs::create_dir_all(&dist);
    println!("cargo:rerun-if-changed=../frontend/dist");
}

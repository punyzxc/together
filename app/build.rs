use std::path::PathBuf;
use std::process::Command;

fn main() {
    slint_build::compile("ui/main.slint").expect("slint compile");
    println!("cargo:rerun-if-changed=together.rc");
    println!("cargo:rerun-if-changed=../design/v3/app-icon.ico");
    embed_resource::compile("together.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("exe icon");
    camera_library();
}

/// The camera "Together" is a library that other programs load, so it has to be a file of its
/// own. It is built here and put into the program, which stays a single file.
fn camera_library() {
    println!("cargo:rerun-if-changed=../crates/together-camera/src");
    println!("cargo:rerun-if-changed=../crates/together-camera/Cargo.toml");
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    // A folder of its own: the outer build holds the lock of the usual one.
    let target = root.join("../target/camera-library");
    let done = Command::new(std::env::var_os("CARGO").expect("cargo"))
        .args(["build", "--release", "-p", "together-camera", "--lib"])
        .arg("--manifest-path")
        .arg(root.join("../Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        // `cargo clippy` checks only; this has to be built.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status()
        .expect("cargo runs");
    assert!(done.success(), "the camera library was not built");
    let library = target.join("release/together_camera.dll");
    println!(
        "cargo:rustc-env=TOGETHER_CAMERA_LIBRARY={}",
        library.display()
    );
}

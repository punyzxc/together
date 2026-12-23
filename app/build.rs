fn main() {
    slint_build::compile("ui/main.slint").expect("slint compile");
    println!("cargo:rerun-if-changed=together.rc");
    println!("cargo:rerun-if-changed=../design/v3/app-icon.ico");
    embed_resource::compile("together.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("exe icon");
}

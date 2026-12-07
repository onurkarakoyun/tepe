fn main() {
    // the app icon (assets/tepe.ico) inside the exe
    embed_resource::compile("tepe.rc", embed_resource::NONE).manifest_optional().unwrap();
    println!("cargo:rerun-if-changed=assets/tepe.ico");
}

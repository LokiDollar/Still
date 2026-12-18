fn main() {
    println!("cargo:rerun-if-changed=assets/still.ico");
    println!("cargo:rerun-if-changed=assets/still.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/still.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Failed to embed Still's Windows icon");
    }
}

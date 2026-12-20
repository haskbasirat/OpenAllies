fn main() {
    println!("cargo:rerun-if-changed=assets/launcher.ico");
    println!("cargo:rerun-if-changed=assets/launcher.rc");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/launcher.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile the OpenAllies icon");
    }
}

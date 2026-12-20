fn main() {
    println!("cargo:rerun-if-changed=../aa-launcher/assets/launcher.ico");
    println!("cargo:rerun-if-changed=game.rc");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("game.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile the OpenAllies game icon");
    }
}

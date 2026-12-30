fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=hermes.rc");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        println!("cargo:rerun-if-changed=assets/icon.png");
        let _ = embed_resource::compile("hermes.rc", embed_resource::NONE);
    }
}

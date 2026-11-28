fn main() {
    // Icon + manifest (per-monitor DPI, modern controls, no admin prompt).
    embed_resource::compile("app.rc", embed_resource::NONE);
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/app.ico");
}

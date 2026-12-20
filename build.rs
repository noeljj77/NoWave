fn main() {
    println!("cargo:rerun-if-changed=assets/nowave.rc");
    println!("cargo:rerun-if-changed=assets/nowave.ico");
    embed_resource::compile("assets/nowave.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile Windows resources");
}

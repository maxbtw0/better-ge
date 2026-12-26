//! Bettet das Programm-Icon in die Windows-EXE ein.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/betterGE.rc");
    println!("cargo:rerun-if-changed=assets/icon/betterGE.ico");
    embed_resource::compile("assets/icon/betterGE.rc", embed_resource::NONE).manifest_optional().unwrap();
}

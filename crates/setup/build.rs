//! Icon, Versionsangaben und Manifest. Ohne Manifest (`asInvoker`) verlangt Windows für jede „Setup“-EXE Adminrechte.

fn main() {
    println!("cargo:rerun-if-changed=setup.rc");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-changed=../app/assets/icon/betterGE.ico");
    embed_resource::compile("setup.rc", embed_resource::NONE).manifest_required().unwrap();
    // C-Laufzeit einbinden: Auf einem frischen PC fehlt vcruntime140.dll, und der Deinstaller würde sonst die aus dem
    // Programmordner laden und damit sperren. Die Universal CRT gehört zu Windows 10.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") && std::env::var("PROFILE").as_deref() == Ok("release") {
        for lib in ["msvcrt.lib", "vcruntime.lib", "libucrt.lib"] {
            println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:{lib}");
        }
        for lib in ["libcmt.lib", "libvcruntime.lib", "ucrt.lib"] {
            println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:{lib}");
        }
    }
}

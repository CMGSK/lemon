fn main() {
    // `sqlx::migrate!` embeds the migrations at compile time, so a new file
    // in this directory has to trigger a rebuild.
    println!("cargo:rerun-if-changed=migrations");

    // On Linux, vendor/webrtc-sys compiles a second copy of cxx.cc against
    // Chromium's hermetic libc++ (std::__Cr) so its bridge symbols match
    // libwebrtc.a. Static libonnxruntime.a (linked by ort-sys) references
    // libstdc++'s std::__cxx11::basic_string::_M_create, which pulls the
    // host-libstdc++ cxx.o out of libcxx.rlib and collides with webrtc-sys's
    // cxx.o. Cargo orders dependents (webrtc-sys) before their dependencies
    // (cxx), so webrtc-sys's libc++ copy is selected first.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg=-Wl,--allow-multiple-definition");
    }
}

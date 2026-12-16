fn main() {
    println!("cargo:rerun-if-changed=macos/encode_bridge.m");

    #[cfg(target_os = "macos")]
    {
        cc::Build::new()
            .file("macos/encode_bridge.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("recordit_encode_macos");

        for fw in [
            "Foundation",
            "AVFoundation",
            "CoreMedia",
            "CoreVideo",
            "AudioToolbox",
            "VideoToolbox",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=macos/capture_bridge.m");

    #[cfg(target_os = "macos")]
    {
        cc::Build::new()
            .file("macos/capture_bridge.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("recordit_capture_macos");

        for fw in [
            "Foundation",
            "AVFoundation",
            "ScreenCaptureKit",
            "CoreMedia",
            "CoreVideo",
            "CoreGraphics",
            "CoreAudio",
            "IOKit",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}

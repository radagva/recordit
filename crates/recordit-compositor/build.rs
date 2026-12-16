fn main() {
    println!("cargo:rerun-if-changed=macos/vision_bridge.m");

    #[cfg(target_os = "macos")]
    {
        cc::Build::new()
            .file("macos/vision_bridge.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("recordit_vision_macos");

        for fw in [
            "Foundation",
            "AppKit",
            "AVFoundation",
            "CoreImage",
            "CoreGraphics",
            "CoreVideo",
            "CoreMedia",
            "ImageIO",
            "Metal",
            "UniformTypeIdentifiers",
            "Vision",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}

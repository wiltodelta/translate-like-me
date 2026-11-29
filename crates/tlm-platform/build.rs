fn main() {
    for src in [
        "cshim/oslog.c",
        "cshim/platform_macos.m",
        "cshim/ax_pasteboard.m",
        "cshim/audio_macos.m",
        "cshim/hotkeys_security.m",
    ] {
        println!("cargo:rerun-if-changed={src}");
    }
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" {
        cc::Build::new()
            .file("cshim/oslog.c")
            .file("cshim/platform_macos.m")
            .file("cshim/ax_pasteboard.m")
            .file("cshim/audio_macos.m")
            .file("cshim/hotkeys_security.m")
            .flag("-fPIC")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("tlm_platform_cshim");
        println!("cargo:rustc-link-lib=dylib=icucore");
        for fw in [
            "AppKit",
            "ApplicationServices",
            "AudioToolbox",
            "AVFoundation",
            "Carbon",
            "CoreAudio",
            "CoreFoundation",
            "CoreGraphics",
            "Foundation",
            "NaturalLanguage",
            "Network",
            "Security",
            "ServiceManagement",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}

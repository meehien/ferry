fn main() {
    // The scroll views are Slint's own; everything else is drawn by the components in ui/.
    // The layout test finds texts by their type, which needs Slint's debug info.
    let tests = std::env::var_os("CARGO_FEATURE_SHOTS").is_some();
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into()).with_debug_info(tests);
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface");
    for file in ["app.rc", "app.manifest", "icon.ico"] {
        println!("cargo:rerun-if-changed={file}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("app.rc", ["MAJOR", "MINOR", "PATCH"].map(|n| format!("{n}={}", std::env::var(format!("CARGO_PKG_VERSION_{n}")).expect("cargo sets it")))).manifest_required().expect("the icon and the manifest");
    }
}

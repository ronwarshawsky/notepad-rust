fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let manifest = root.join("app.manifest");
        let resources = root.join("assets");
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("nr.res");
        let target = std::env::var("TARGET").unwrap();
        let mut compiler = cc::windows_registry::find_tool(&target, "rc.exe")
            .expect("Windows SDK resource compiler rc.exe is required to build NR")
            .to_command();
        let status = compiler.arg("/nologo").arg(format!("/I{}", resources.display()))
            .arg(format!("/fo{}", output.display())).arg(resources.join("nr.rc"))
            .status().expect("could not start Windows SDK resource compiler");
        assert!(status.success(), "Windows SDK resource compiler failed: {status}");
        println!("cargo:rerun-if-changed=assets/nr.rc");
        println!("cargo:rerun-if-changed=assets/nr.ico");
        println!("cargo:rustc-link-arg-bin=rust-notepad={}", output.display());
        println!("cargo:rerun-if-changed=app.manifest");
        println!("cargo:rustc-link-arg-bin=rust-notepad=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=rust-notepad=/MANIFESTINPUT:{}", manifest.display());
    }
}

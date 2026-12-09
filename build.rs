fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let scintilla = root.join("vendor/scintilla");
        let mut native = cc::Build::new();
        native.cpp(true).std("c++17").flag("/EHsc").flag("/utf-8")
            .define("UNICODE", None).define("_UNICODE", None)
            .include(scintilla.join("include")).include(scintilla.join("src"));
        let mut sources: Vec<_> = std::fs::read_dir(scintilla.join("src")).expect("Scintilla source directory")
            .map(|entry| entry.expect("Scintilla source entry").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "cxx"))
            .collect();
        sources.sort();
        for source in sources { native.file(source); }
        for source in ["HanjaDic", "PlatWin", "ListBox", "SurfaceGDI", "SurfaceD2D", "ScintillaWin"] {
            native.file(scintilla.join("win32").join(format!("{source}.cxx")));
        }
        native.compile("nr_scintilla");
        for library in ["gdi32", "imm32", "ole32", "oleaut32", "advapi32", "user32"] {
            println!("cargo:rustc-link-lib={library}");
        }
        println!("cargo:rerun-if-changed=vendor/scintilla");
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

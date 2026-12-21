fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-env-changed=PRISM_TEST_LIBMPV_PATH");
        if let Some(library) = std::env::var_os("PRISM_TEST_LIBMPV_PATH") {
            let path = std::path::Path::new(&library);
            if let Some(directory) = path.parent().filter(|dir| dir.is_absolute()) {
                let directory = directory.display();
                println!("cargo:rustc-link-arg-tests=-Wl,-rpath,{directory}");
            }
        }
    }
    tauri_build::build();
}

fn main() {
    // GPU build: load the CUDA DLLs lazily, so main() can first add %CUDA_PATH%\bin to the
    // DLL search path (the CUDA installer does not always put it on the system PATH).
    if std::env::var_os("CARGO_FEATURE_CUDA").is_some() && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in ["cublas64_12.dll", "cudart64_12.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    tauri_build::build()
}

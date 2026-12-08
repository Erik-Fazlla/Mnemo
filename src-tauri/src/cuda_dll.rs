//! Finding and loading the CUDA runtime DLLs on Windows.
//!
//! The CUDA installer does not put its `bin` folder on PATH, so GPU builds delay-load the CUDA
//! DLLs and resolve them here (from the delay-load hook in main.rs). Each DLL is loaded with
//! its own folder on the search path, because cublas64_12.dll itself imports cublasLt64_12.dll
//! from the same folder; a plain LoadLibrary would fail on that dependency.

/// DLLs the CUDA backend needs at transcription time. `preflight` loads them all up front, so a
/// missing one makes Mnemo fall back to the CPU instead of crashing mid-transcription.
#[cfg(feature = "cuda")]
pub const REQUIRED: [&str; 3] = ["cudart64_12.dll", "cublas64_12.dll", "cublasLt64_12.dll"];

const CUDA_VARS: [&str; 5] = ["CUDA_PATH", "CUDA_PATH_V12_9", "CUDA_PATH_V12_8", "CUDA_PATH_V12_6", "CUDA_PATH_V12_4"];
const DEFAULT_ROOT: &str = r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA";

/// Candidate `bin` folders: env vars first, then any v12.x under the default install folder
/// (covers processes started before CUDA was installed, which never received CUDA_PATH).
pub fn bin_dirs() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> =
        CUDA_VARS.iter().filter_map(std::env::var_os).map(std::path::PathBuf::from).collect();
    if let Ok(dirs) = std::fs::read_dir(DEFAULT_ROOT) {
        let mut v: Vec<_> = dirs
            .flatten()
            .map(|d| d.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("v12.")))
            .collect();
        v.sort();
        roots.extend(v.into_iter().rev());
    }
    let mut out = Vec::new();
    for r in roots {
        for b in [r.join("bin"), r.join("bin").join("x64")] {
            if b.is_dir() && !out.contains(&b) {
                out.push(b);
            }
        }
    }
    out
}

/// Load `name` (lower case is fine) from a CUDA `bin` folder. Returns the module handle, or
/// None when it is not a CUDA DLL found there or it fails to load.
#[cfg(windows)]
pub fn load(name: &str) -> Option<*const std::ffi::c_void> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    };
    if !name.to_ascii_lowercase().ends_with(".dll") {
        return None;
    }
    for dir in bin_dirs() {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: NUL-terminated wide absolute path to an existing file. DLL_LOAD_DIR lets its
        // own imports (cublasLt for cublas) resolve from the same folder.
        let h = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        };
        if !h.is_null() {
            return Some(h as *const std::ffi::c_void);
        }
    }
    None
}

/// Load every DLL the GPU path needs. Err names the first one that could not be loaded.
#[cfg(all(windows, feature = "cuda"))]
pub fn preflight() -> Result<(), String> {
    for dll in REQUIRED {
        if load(dll).is_none() {
            return Err(format!("{dll} not found (looked in {:?})", bin_dirs()));
        }
    }
    Ok(())
}

// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    mnemo_app::run()
}

/// GPU builds delay-load the CUDA DLLs (see build.rs) because the CUDA installer does not always
/// put its `bin` folder on PATH. whisper.cpp touches CUDA during static initialization, before
/// `main` runs, so the lookup is done in the MSVC delay-load notify hook, which the loader
/// consults first, at any time: it loads the DLL from %CUDA_PATH%\bin.
#[cfg(all(windows, feature = "cuda"))]
mod cuda_delay_load {
    use std::ffi::{c_void, CStr};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    #[repr(C)]
    pub struct DelayLoadInfo {
        cb: u32,
        pidd: *const c_void,
        ppfn: *mut *const c_void,
        sz_dll: *const i8,
        dlp: [u64; 2],
        hmod_cur: *mut c_void,
        pfn_cur: *const c_void,
        dw_last_error: u32,
    }

    const DLI_NOTE_PRE_LOAD_LIBRARY: u32 = 1;
    const CUDA_VARS: [&str; 5] = ["CUDA_PATH", "CUDA_PATH_V12_9", "CUDA_PATH_V12_8", "CUDA_PATH_V12_6", "CUDA_PATH_V12_4"];

    unsafe extern "system" fn hook(notify: u32, info: *const DelayLoadInfo) -> *const c_void {
        if notify != DLI_NOTE_PRE_LOAD_LIBRARY || info.is_null() {
            return std::ptr::null();
        }
        // SAFETY: the loader passes a valid DelayLoadInfo whose szDll is a NUL-terminated name.
        let name = match unsafe { CStr::from_ptr((*info).sz_dll) }.to_str() {
            Ok(n) => n.to_ascii_lowercase(),
            Err(_) => return std::ptr::null(),
        };
        if !(name.starts_with("cublas") || name.starts_with("cudart")) {
            return std::ptr::null();
        }
        // Env vars first; then the default install folder (covers processes started before
        // CUDA was installed, which never received CUDA_PATH).
        let mut roots: Vec<std::path::PathBuf> =
            CUDA_VARS.iter().filter_map(std::env::var_os).map(std::path::PathBuf::from).collect();
        if let Ok(dirs) = std::fs::read_dir(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA") {
            let mut v: Vec<_> = dirs.flatten().map(|d| d.path()).filter(|p| {
                p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("v12.")).unwrap_or(false)
            }).collect();
            v.sort();
            roots.extend(v.into_iter().rev());
        }
        for root in roots {
            let path = root.join("bin").join(&name);
            if !path.exists() {
                continue;
            }
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: NUL-terminated wide path to an existing file.
            let h = unsafe { LoadLibraryW(wide.as_ptr()) };
            if !h.is_null() {
                return h as *const c_void;
            }
        }
        std::ptr::null() // fall back to the normal search order
    }

    #[no_mangle]
    #[used]
    pub static __pfnDliNotifyHook2: unsafe extern "system" fn(u32, *const DelayLoadInfo) -> *const c_void = hook;
}

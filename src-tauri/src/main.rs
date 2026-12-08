// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    mnemo_app::run()
}

/// GPU builds delay-load the CUDA DLLs (see build.rs) because the CUDA installer does not put
/// its `bin` folder on PATH. whisper.cpp touches CUDA during static initialization, before
/// `main` runs, so the lookup is done in the MSVC delay-load notify hook, which the loader
/// consults first, at any time: it loads the DLL from the CUDA `bin` folder.
#[cfg(all(windows, feature = "cuda"))]
mod cuda_delay_load {
    use std::ffi::{c_void, CStr};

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

    unsafe extern "system" fn hook(notify: u32, info: *const DelayLoadInfo) -> *const c_void {
        if notify != DLI_NOTE_PRE_LOAD_LIBRARY || info.is_null() {
            return std::ptr::null();
        }
        // SAFETY: the loader passes a valid DelayLoadInfo whose szDll is a NUL-terminated name.
        let name = match unsafe { CStr::from_ptr((*info).sz_dll) }.to_str() {
            Ok(n) => n.to_ascii_lowercase(),
            Err(_) => return std::ptr::null(),
        };
        // Null falls back to the normal search order (and a clean delay-load failure).
        mnemo_app::cuda_dll::load(&name).unwrap_or(std::ptr::null())
    }

    #[no_mangle]
    #[used]
    pub static __pfnDliNotifyHook2: unsafe extern "system" fn(u32, *const DelayLoadInfo) -> *const c_void = hook;
}

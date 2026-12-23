//! The camera called "Together" (ADR-0009). Discord reads cameras through DirectShow only, so
//! this is a DirectShow source filter. Windows loads it into the program that chose the camera;
//! nothing is put into other programs by us. It takes its pictures from memory that is shared
//! with Together and knows nothing else: no camera, no network, no files.

mod filter;
pub mod install;
mod media;
pub mod share;

pub use filter::{class_factory, CAMERA};
pub use media::{HEIGHT, PICTURE, WIDTH};

use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE, S_OK};

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    id: *const GUID,
    out: *mut *mut std::ffi::c_void,
) -> HRESULT {
    if class.is_null() || id.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked above; COM passes readable and writable memory.
    unsafe {
        *out = std::ptr::null_mut();
        if *class != CAMERA {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        class_factory().query(id, out)
    }
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if filter::in_use() {
        S_FALSE
    } else {
        S_OK
    }
}

//! Makes the camera known to Windows, for the current user only: no administrator is needed and
//! nobody else on the computer sees it. [`remove`] takes every trace back.

use crate::filter::CAMERA;
use std::path::{Path, PathBuf};
use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Media::MediaFoundation::CLSID_VideoInputDeviceCategory;
use windows::Win32::System::Registry::{
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

/// What people see in the list of cameras.
pub const NAME: &str = "Together";
const CLASSES: &str = "Software\\Classes";

struct Place(String);

impl Place {
    fn class(&self) -> String {
        format!("{}\\CLSID\\{{{CAMERA:?}}}", self.0)
    }

    /// The entry in the list of cameras.
    fn listed(&self) -> String {
        let list = CLSID_VideoInputDeviceCategory;
        format!("{}\\CLSID\\{{{list:?}}}\\Instance\\{{{CAMERA:?}}}", self.0)
    }

    fn install(&self, library: &Path) -> Result<()> {
        let class = self.class();
        let server = format!("{class}\\InprocServer32");
        set(&class, None, NAME)?;
        set(&server, None, &library.to_string_lossy())?;
        set(&server, Some("ThreadingModel"), "Both")?;
        // Last, so that nobody finds a camera that is only half there.
        let listed = self.listed();
        set(&listed, Some("CLSID"), &format!("{{{CAMERA:?}}}"))?;
        set(&listed, Some("FriendlyName"), NAME)
    }

    fn remove(&self) -> Result<()> {
        for key in [self.listed(), self.class()] {
            // SAFETY: a call with a valid text.
            let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
            if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
                return r.ok();
            }
        }
        Ok(())
    }

    fn installed(&self) -> Option<PathBuf> {
        get(&self.listed(), "CLSID")?;
        get(&format!("{}\\InprocServer32", self.class()), "").map(PathBuf::from)
    }
}

fn set(key: &str, name: Option<&str>, value: &str) -> Result<()> {
    let (key, name) = (HSTRING::from(key), name.map(HSTRING::from));
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    // SAFETY: valid texts, and a value with its size in bytes.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            name,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    }
    .ok()
}

fn get(key: &str, name: &str) -> Option<String> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer has `size` bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let n = (size as usize / 2).checked_sub(1)?;
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Adds the camera. `library` must stay where it is as long as the camera is installed.
pub fn install(library: &Path) -> Result<()> {
    Place(CLASSES.into()).install(library)
}

/// Takes the camera out of the lists. Programs that use it now keep it until they end.
pub fn remove() -> Result<()> {
    Place(CLASSES.into()).remove()
}

/// The library of the installed camera.
pub fn installed() -> Option<PathBuf> {
    Place(CLASSES.into()).installed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_and_goes_without_a_trace() {
        let root = format!("Software\\Together-Test-{}", std::process::id());
        let p = Place(root.clone());
        assert_eq!(p.installed(), None);
        p.remove().expect("nothing to remove is fine");
        let library = Path::new("C:\\Test Ω\\camera.dll");
        p.install(library).unwrap();
        p.install(library).expect("twice changes nothing");
        assert_eq!(p.installed().as_deref(), Some(library));
        let model = format!("{}\\InprocServer32", p.class());
        assert_eq!(get(&model, "ThreadingModel").as_deref(), Some("Both"));
        assert_eq!(get(&p.listed(), "FriendlyName").as_deref(), Some(NAME));
        assert!(p
            .class()
            .ends_with("{6F0A8E52-3C1D-4B7E-9A54-7D0C5B1E2F93}"));
        p.remove().unwrap();
        assert_eq!(p.installed(), None);
        assert_eq!(get(&p.class(), ""), None);
        // SAFETY: the key of this test.
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)) };
    }
}

//! Autostart helper (HKCU Run). Default OFF; the registry is only touched when
//! [`Autostart::set_enabled`] is called explicitly by a user action.

use std::io;
use std::path::Path;

/// Registry value name under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub const RUN_VALUE_NAME: &str = "Together";

/// Storage behind the autostart entry. Abstracted so tests never write the registry.
pub trait AutostartBackend {
    fn get(&self) -> io::Result<Option<String>>;
    fn set(&mut self, command: &str) -> io::Result<()>;
    fn remove(&mut self) -> io::Result<()>;
}

pub struct Autostart<B: AutostartBackend> {
    backend: B,
}

impl<B: AutostartBackend> Autostart<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub fn is_enabled(&self) -> io::Result<bool> {
        Ok(self.backend.get()?.is_some())
    }

    /// Enables (writes the quoted executable path) or disables (removes the value).
    pub fn set_enabled(&mut self, enabled: bool, exe: &Path) -> io::Result<()> {
        if enabled {
            self.backend.set(&command_for(exe))
        } else {
            self.backend.remove()
        }
    }
}

/// Quoted command line for the Run value.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Real HKCU Run backend.
#[derive(Default)]
pub struct RegistryAutostart;

mod registry {
    use super::RUN_VALUE_NAME;
    use std::io;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

    fn check(code: WIN32_ERROR) -> io::Result<()> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code.0 as i32))
        }
    }

    /// Opens or creates the Run key with `access`; the key is closed by the caller.
    fn open(
        access: windows::Win32::System::Registry::REG_SAM_FLAGS,
        create: bool,
    ) -> io::Result<HKEY> {
        let mut key = HKEY::default();
        // SAFETY: `key` is a valid out pointer; RUN_KEY is a static NUL-terminated string.
        let code = unsafe {
            if create {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    RUN_KEY,
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    access,
                    None,
                    &mut key,
                    None,
                )
            } else {
                RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, access, &mut key)
            }
        };
        check(code)?;
        Ok(key)
    }

    pub fn get() -> io::Result<Option<String>> {
        let key = match open(KEY_QUERY_VALUE, false) {
            Ok(k) => k,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return Ok(None),
            Err(e) => return Err(e),
        };
        let name: Vec<u16> = RUN_VALUE_NAME.encode_utf16().chain(Some(0)).collect();
        let mut len = 0u32;
        // SAFETY: `key` is open; a null data pointer asks only for the size.
        let code = unsafe {
            RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, Some(&mut len))
        };
        let result = if code == ERROR_FILE_NOT_FOUND {
            Ok(None)
        } else if let Err(e) = check(code) {
            Err(e)
        } else {
            let mut buf = vec![0u16; (len as usize).div_ceil(2)];
            let mut len2 = (buf.len() * 2) as u32;
            // SAFETY: `buf` has `len2` bytes of writable storage.
            let code = unsafe {
                RegQueryValueExW(
                    key,
                    PCWSTR(name.as_ptr()),
                    None,
                    None,
                    Some(buf.as_mut_ptr().cast()),
                    Some(&mut len2),
                )
            };
            check(code).map(|()| {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                Some(String::from_utf16_lossy(&buf[..n]))
            })
        };
        // SAFETY: `key` was opened above and is closed exactly once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        result
    }

    pub fn set(command: &str) -> io::Result<()> {
        let key = open(KEY_SET_VALUE, true)?;
        let name: Vec<u16> = RUN_VALUE_NAME.encode_utf16().chain(Some(0)).collect();
        let data: Vec<u8> = command
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: `key` is open with KEY_SET_VALUE; `data` is a NUL-terminated UTF-16 buffer.
        let code = unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)) };
        // SAFETY: closes the key opened above exactly once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        check(code)
    }

    pub fn remove() -> io::Result<()> {
        let key = match open(KEY_SET_VALUE, false) {
            Ok(k) => k,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return Ok(()),
            Err(e) => return Err(e),
        };
        let name: Vec<u16> = RUN_VALUE_NAME.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `key` is open with KEY_SET_VALUE.
        let code = unsafe { RegDeleteValueW(key, PCWSTR(name.as_ptr())) };
        // SAFETY: closes the key opened above exactly once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(code)
        }
    }
}

impl AutostartBackend for RegistryAutostart {
    fn get(&self) -> io::Result<Option<String>> {
        registry::get()
    }
    fn set(&mut self, command: &str) -> io::Result<()> {
        registry::set(command)
    }
    fn remove(&mut self) -> io::Result<()> {
        registry::remove()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[derive(Default)]
    struct Fake {
        value: Option<String>,
        writes: u32,
    }

    impl AutostartBackend for Fake {
        fn get(&self) -> io::Result<Option<String>> {
            Ok(self.value.clone())
        }
        fn set(&mut self, command: &str) -> io::Result<()> {
            self.value = Some(command.to_owned());
            self.writes += 1;
            Ok(())
        }
        fn remove(&mut self) -> io::Result<()> {
            self.value = None;
            self.writes += 1;
            Ok(())
        }
    }

    #[test]
    fn default_off_and_no_write_on_construction() {
        let a = Autostart::new(Fake::default());
        assert!(!a.is_enabled().unwrap());
        assert_eq!(a.backend.writes, 0);
    }

    #[test]
    fn enable_then_disable() {
        let exe = PathBuf::from("together.exe");
        let mut a = Autostart::new(Fake::default());
        a.set_enabled(true, &exe).unwrap();
        assert!(a.is_enabled().unwrap());
        assert_eq!(a.backend.value.as_deref(), Some("\"together.exe\""));
        a.set_enabled(false, &exe).unwrap();
        assert!(!a.is_enabled().unwrap());
    }
}

//! Автозапуск Windows для поточного користувача.

#[cfg(not(windows))]
use std::io;

#[cfg(windows)]
mod registry {
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_ANY,
    };

    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const NAME: &str = "ShkilniDzvinky";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn command(exe: &Path) -> Vec<u16> {
        let path: Vec<_> = exe.as_os_str().encode_wide().collect();
        // Префікс локального дослівного шляху не потрібен команді автозапуску.
        let prefix = wide(r"\\?\");
        let path = if path.get(5) == Some(&u16::from(b':')) {
            path.strip_prefix(&prefix[..prefix.len() - 1])
                .unwrap_or(&path)
        } else {
            &path
        };
        wide(&format!(
            "\"{}\" --tray",
            std::ffi::OsString::from_wide(path).to_string_lossy()
        ))
    }

    pub fn enabled() -> io::Result<bool> {
        let mut size = 0;
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(NAME).as_ptr(),
                RRF_RT_ANY,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        match code {
            ERROR_SUCCESS => Ok(true),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
            err => Err(io::Error::from_raw_os_error(err as i32)),
        }
    }

    pub fn set(enabled: bool) -> io::Result<()> {
        let key = wide(RUN);
        let name = wide(NAME);
        let code = if enabled {
            let data = command(&std::env::current_exe()?);
            if data.len() > 260 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Шлях до програми задовгий для автозапуску Windows",
                ));
            }
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        };
        match code {
            ERROR_SUCCESS => Ok(()),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if !enabled => Ok(()),
            err => Err(io::Error::from_raw_os_error(err as i32)),
        }
    }

    #[test]
    fn startup_command_quotes_a_windows_path_with_spaces() {
        let exe = Path::new(r"C:\Шкільні програми\dzvinky.exe");
        let value = command(exe);
        assert_eq!(
            String::from_utf16_lossy(&value[..value.len() - 1]),
            format!("\"{}\" --tray", exe.display())
        );
        assert_eq!(value.last(), Some(&0));
    }
}

#[cfg(windows)]
pub use registry::{enabled, set};

#[cfg(not(windows))]
pub fn enabled() -> io::Result<bool> {
    Ok(false)
}

#[cfg(not(windows))]
pub fn set(_: bool) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

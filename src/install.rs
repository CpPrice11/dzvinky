//! Native Windows installation and release packaging.

use std::{
    fs::{self, File},
    io,
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

pub const INSTALLER_NAME: &str = "dzvinky-install-x64.exe";

pub fn install() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    {
        let source = std::env::current_exe()?;
        let destination = std::path::PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?,
        )
        .join("Programs/ShkilniDzvinky");
        let menu = windows_install::programs()?.join("ShkilniDzvinky");
        windows_install::install_to(&source, &destination, &menu)?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Installation is available on Windows".into())
}

pub fn package(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(directory)?;
    let executable = std::env::current_exe()?;
    let release_exe = directory.join("dzvinky-windows-x64.exe");
    fs::copy(&executable, &release_exe)?;
    let mut archive = ZipWriter::new(File::create(directory.join("dzvinky-windows-x64.zip"))?);
    for name in ["dzvinky.exe", "target/release/dzvinky.exe", INSTALLER_NAME] {
        archive.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        io::copy(&mut File::open(&executable)?, &mut archive)?;
    }
    archive.finish()?;
    fs::write(
        directory.join("tag.txt"),
        format!("v{}\n", crate::release_update::VERSION),
    )?;
    Ok(())
}

#[cfg(windows)]
mod windows_install {
    use crate::release_update::copy_atomic;
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    use windows::{
        core::{Interface, HSTRING, PCWSTR},
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{
                FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
            },
        },
    };

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    pub fn programs() -> windows::core::Result<PathBuf> {
        unsafe {
            let path = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
            let result = path.to_hstring();
            CoTaskMemFree(Some(path.0.cast()));
            Ok(PathBuf::from(result.to_os_string()))
        }
    }

    pub fn install_to(
        source: &Path,
        destination: &Path,
        menu: &Path,
    ) -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(destination)?;
        fs::create_dir_all(menu)?;
        let target = destination.join("dzvinky.exe");
        if fs::canonicalize(&target).ok().as_ref() != Some(&source.canonicalize()?) {
            copy_atomic(source, &target)?;
        }
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apartment = Apartment;
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let binary = HSTRING::from(target.as_os_str());
            let working = HSTRING::from(destination.as_os_str());
            let link_path = HSTRING::from(menu.join("Dzvinky.lnk").as_os_str());
            shortcut.SetPath(PCWSTR(binary.as_ptr()))?;
            shortcut.SetWorkingDirectory(PCWSTR(working.as_ptr()))?;
            shortcut.SetIconLocation(PCWSTR(binary.as_ptr()), 0)?;
            shortcut
                .cast::<IPersistFile>()?
                .Save(PCWSTR(link_path.as_ptr()), true)?;
        }
        Ok(())
    }

    #[test]
    fn install_and_upgrade_preserve_the_schedule() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let input = temp.path().join("installer.exe");
        let destination = temp.path().join("program files");
        let menu = temp.path().join("start menu");
        fs::write(&input, "first")?;
        install_to(&input, &destination, &menu)?;
        let schedule = destination.join("schedule.json");
        fs::write(&schedule, "user data")?;
        fs::write(&input, "second")?;
        install_to(&input, &destination, &menu)?;
        assert_eq!(
            fs::read_to_string(destination.join("dzvinky.exe"))?,
            "second"
        );
        assert_eq!(fs::read_to_string(schedule)?, "user data");
        assert!(menu.join("Dzvinky.lnk").is_file());
        Ok(())
    }
}

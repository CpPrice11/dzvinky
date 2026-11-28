#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Шкільні дзвінки — нативний застосунок на Rust (eframe/egui).
//!
//! Можливості:
//!  * розклад: час, MP3-файл, дні тижня, гучність, вимкнення окремих дзвінків;
//!  * відтворення MP3 у потрібну хвилину (Windows Media Foundation);
//!  * автозбереження розкладу у data/schedule.json;
//!  * резервні копії у backups/ + експорт/імпорт через діалог файлів;
//!  * журнал подій у вікні та у logs/bells.log.

mod app;
mod autostart;
mod bundle;
mod calendar;
mod controls;
mod install;
mod model;
mod player;
mod release_update;
mod scheduler;
mod storage;
mod theme;
mod updates;
mod validation;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--apply-update") {
        let ok = match args.as_slice() {
            [_, directory, target, parent] => parent
                .to_str()
                .and_then(|value| value.parse().ok())
                .is_some_and(|parent| {
                    release_update::finish(directory.as_ref(), target.as_ref(), parent)
                }),
            _ => false,
        };
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let [flag, directory] = args.as_slice() {
        if flag == "--package-release" {
            std::process::exit(if install::package(directory.as_ref()).is_ok() {
                0
            } else {
                1
            });
        }
    }
    let installer_name = std::env::current_exe().ok().is_some_and(|path| {
        path.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(install::INSTALLER_NAME))
    });
    if installer_name || args.first().is_some_and(|arg| arg == "--install") {
        let result = install::install();
        #[cfg(windows)]
        {
            use windows::core::{HSTRING, PCWSTR};
            use windows::Win32::UI::WindowsAndMessaging::{
                MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
            };
            let title = HSTRING::from("Шкільні дзвінки");
            let (message, icon) = match &result {
                Ok(()) => (
                    "Готово. Ярлик Dzvinky додано в меню «Пуск».".into(),
                    MB_ICONINFORMATION,
                ),
                Err(error) => (
                    format!("Не вдалося встановити програму: {error}"),
                    MB_ICONERROR,
                ),
            };
            let message = HSTRING::from(message);
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(message.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK | icon,
                )
            };
        }
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    let start_in_tray = cfg!(windows) && std::env::args_os().skip(1).any(|arg| arg == "--tray");
    // Робимо паніки видимими у logs/bells.log, не змінюючи поведінку.
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&'static str>()
            .map(|text| (*text).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "невідома паніка".to_string());
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "невідоме місце".to_string());
        app::log_file_line(&format!("ERR ПАНІКА: {message} ({location})"));
    }));

    // Хендл живе до кінця main(), тому іменований Mutex не звільняється,
    // поки працює перша копія.
    let _instance_mutex = single_instance_guard(start_in_tray);

    const WINDOW_ICON_BYTES: &[u8] = include_bytes!("../assets/icon-256.rgba");
    let window_icon = if WINDOW_ICON_BYTES.len() == 256 * 256 * 4 {
        Some(egui::IconData {
            rgba: WINDOW_ICON_BYTES.to_vec(),
            width: 256,
            height: 256,
        })
    } else {
        None
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([960.0, 600.0])
        .with_min_inner_size([480.0, 360.0])
        .with_maximized(!start_in_tray)
        .with_title("Шкільні дзвінки");
    if start_in_tray {
        viewport = viewport
            .with_position([-32000.0, -32000.0])
            .with_active(false)
            .with_taskbar(false);
    }
    if let Some(icon) = window_icon {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Шкільні дзвінки",
        options,
        Box::new(move |cc| Ok(Box::new(app::DzvinokApp::new(cc, start_in_tray)?))),
    )
}

/// Іменований Mutex на всю сесію користувача. Повертає хендл, який треба
/// тримати до кінця `main()`; за помилки створення не блокує запуск.
fn single_instance_guard(_quiet: bool) -> isize {
    #[cfg(windows)]
    unsafe {
        const ERROR_ALREADY_EXISTS: u32 = 183;

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(
                lpMutexAttributes: *const std::ffi::c_void,
                bInitialOwner: i32,
                lpName: *const u16,
            ) -> isize;
            fn GetLastError() -> u32;
        }

        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, u_type: u32) -> i32;
        }

        let name: Vec<u16> = "Local\\ShkilniDzvinkyRust\0".encode_utf16().collect();
        let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if handle == 0 {
            let err = GetLastError();
            app::log_file_line(&format!(
                "ERR Захист від другої копії: CreateMutexW помилка {err}"
            ));
            return 0;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if _quiet {
                std::process::exit(0);
            }
            let text: Vec<u16> =
                "Програма вже запущена. Шукайте іконку дзвіночка в треї біля годинника.\0"
                    .encode_utf16()
                    .collect();
            let caption: Vec<u16> = "Шкільні дзвінки — вже запущено\0".encode_utf16().collect();
            let _ = MessageBoxW(0, text.as_ptr(), caption.as_ptr(), 0x40);
            std::process::exit(0);
        }
        handle
    }

    #[cfg(not(windows))]
    {
        0
    }
}

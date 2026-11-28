use crate::release_update::{self, Status, VERSION};
use eframe::egui::{self, RichText};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

pub struct Updates {
    directory: PathBuf,
    next_check: Instant,
    check: Option<Receiver<Status>>,
    status: Option<Status>,
}

impl Updates {
    pub fn new(base: &Path) -> Self {
        let directory = base.join("updates");
        let status = release_update::read_status(&directory);
        Self {
            directory,
            status,
            next_check: Instant::now(),
            check: None,
        }
    }

    pub fn tick(&mut self) {
        if let Some(receiver) = &self.check {
            match receiver.try_recv() {
                Ok(status) => {
                    self.status = Some(status);
                    self.check = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.check = None;
                    self.status = Some(Status::error("Update check stopped"));
                }
            }
        } else if release_update::AVAILABLE && Instant::now() >= self.next_check {
            self.start_check();
        }
    }

    fn start_check(&mut self) {
        self.next_check = Instant::now() + Duration::from_secs(6 * 60 * 60);
        let directory = self.directory.clone();
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new()
            .name("dzvinky-update".into())
            .spawn(move || {
                let _ = send.send(release_update::check(&directory));
            }) {
            Ok(_) => self.check = Some(receive),
            Err(error) => self.status = Some(Status::error(error)),
        }
    }

    pub fn install_after_exit(&self) -> io::Result<()> {
        release_update::start_installer(&self.directory)
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let language = language_index();
        let label = |values: [&'static str; 3]| values[language];
        ui.label(
            RichText::new(format!(
                "{} {VERSION}",
                label(["Версія", "Version", "Версия"])
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                self.check.is_none() && release_update::AVAILABLE,
                egui::Button::new(label([
                    "Перевірити оновлення",
                    "Check for updates",
                    "Проверить обновления",
                ])),
            )
            .clicked()
        {
            self.start_check();
        }
        if self.check.is_some() {
            ui.label(label([
                "Перевіряю GitHub…",
                "Checking GitHub…",
                "Проверяю GitHub…",
            ]));
        } else if let Some(status) = &self.status {
            match status.state.as_str() {
                "current" => {
                    ui.label(label([
                        "Новіших оновлень не знайдено",
                        "No newer release found",
                        "Более новых обновлений нет",
                    ]));
                }
                "installed" => {
                    ui.label(format!(
                        "{} {}",
                        label(["Встановлено версію", "Installed version", "Установлена версия"]),
                        status.version
                    ));
                }
                "ready" if status.version != VERSION => {
                    ui.label(format!(
                        "{} {}",
                        label([
                            "Завантажено версію",
                            "Downloaded version",
                            "Загружена версия"
                        ]),
                        status.version
                    ));
                    ui.label(label([
                        "Встановиться після виходу через трей.",
                        "Installs after exiting from the tray.",
                        "Установится после выхода через трей.",
                    ]));
                }
                "error" => {
                    ui.label(label([
                        "Помилка оновлення",
                        "Update failed",
                        "Ошибка обновления",
                    ]))
                    .on_hover_text(&status.message);
                }
                _ => {}
            }
        }
    }
}

fn language_index() -> usize {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        match unsafe { GetUserDefaultUILanguage() } & 0x03ff {
            0x22 => 0,
            0x19 => 2,
            _ => 1,
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

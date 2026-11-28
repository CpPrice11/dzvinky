//! GitHub Releases are checked without blocking the bell scheduler.

use eframe::egui::{self, RichText};
use serde::Deserialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const REPOSITORY: &str = "CpPrice11/dzvinky";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const SCRIPT: &str = include_str!("../updater.ps1");

#[derive(Deserialize)]
struct Status {
    state: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    message: String,
}

pub struct Updates {
    directory: PathBuf,
    next_check: Instant,
    check: Option<Child>,
    status: Option<Status>,
}

impl Updates {
    pub fn new(base: &Path) -> Self {
        let directory = base.join("updates");
        let status = read_status(&directory);
        Self {
            directory,
            status,
            next_check: Instant::now(),
            check: None,
        }
    }

    pub fn tick(&mut self) {
        if let Some(child) = &mut self.check {
            match child.try_wait() {
                Ok(Some(_)) => {
                    self.check = None;
                    self.status = read_status(&self.directory);
                }
                Ok(None) => {}
                Err(err) => {
                    self.check = None;
                    self.report_error(err);
                }
            }
        } else if cfg!(all(windows, not(debug_assertions))) && Instant::now() >= self.next_check {
            self.start_check();
        }
    }

    fn start_check(&mut self) {
        if self.check.is_some() {
            return;
        }
        self.next_check = Instant::now() + Duration::from_secs(6 * 60 * 60);
        match self
            .command("Check")
            .and_then(|mut command| command.spawn())
        {
            Ok(child) => self.check = Some(child),
            Err(err) => self.report_error(err),
        }
    }

    fn report_error(&mut self, error: io::Error) {
        self.status = Some(Status {
            state: "error".into(),
            version: String::new(),
            message: error.to_string(),
        });
    }

    pub fn install_after_exit(&self) -> io::Result<()> {
        if !cfg!(all(windows, not(debug_assertions)))
            || !self.directory.join("ready.json").is_file()
        {
            return Ok(());
        }
        let executable = std::env::current_exe()?;
        self.command("Install")?
            .arg("-Executable")
            .arg(executable)
            .arg("-ParentId")
            .arg(std::process::id().to_string())
            .spawn()?;
        Ok(())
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
                self.check.is_none() && cfg!(all(windows, not(debug_assertions))),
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
                "current" | "installed" => {
                    ui.label(label([
                        "Встановлено актуальну версію",
                        "Up to date",
                        "Установлена актуальная версия",
                    ]));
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

    fn command(&self, action: &str) -> io::Result<Command> {
        let script = self.directory.join(format!("updater-{VERSION}.ps1"));
        fs::create_dir_all(&self.directory)?;
        if fs::read_to_string(&script).ok().as_deref() != Some(SCRIPT) {
            fs::write(&script, SCRIPT)?;
        }
        let mut command = Command::new("powershell.exe");
        command
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .args([
                "-Action",
                action,
                "-Repository",
                REPOSITORY,
                "-Current",
                VERSION,
                "-Directory",
            ])
            .arg(&self.directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        Ok(command)
    }
}

fn read_status(directory: &Path) -> Option<Status> {
    let bytes = fs::read(directory.join("status.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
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

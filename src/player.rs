//! Відтворення звуку на Windows через PowerShell + Windows Media Foundation.
//! Кожен дзвінок — окремий процес, тож довгий файл не блокує інтерфейс.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Не показувати консольне вікно PowerShell.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Player {
    base: PathBuf,
    children: Vec<(Child, String)>,
}

impl Player {
    pub fn new(base: PathBuf) -> Self {
        Self {
            base,
            children: Vec::new(),
        }
    }

    pub fn play(&mut self, file: &Path, volume: u8, description: String) -> Result<(), String> {
        if !cfg!(windows) {
            return Err("Відтворення реалізовано для Windows".into());
        }

        let script = self.base.join(crate::storage::PLAYER_SCRIPT);
        if !script.exists() {
            return Err(format!("Немає файлу {}", script.display()));
        }

        let mut command = Command::new("powershell.exe");
        command
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Sta")
            .arg("-ExecutionPolicy")
            .arg("Bypass")
            .arg("-File")
            .arg(&script)
            .arg("-FilePath")
            .arg(file)
            .arg("-Volume")
            .arg(volume.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);

        let child = command
            .spawn()
            .map_err(|e| format!("Не вдалось запустити відтворення: {e}"))?;

        self.children.push((child, description));
        Ok(())
    }

    pub fn tick(&mut self, report: impl Fn(String, bool)) {
        self.children.retain_mut(|(child, description)| {
            match child.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) if status.success() => {
                    report(format!("Відтворено: {description}"), true);
                }
                Ok(Some(status)) => {
                    let reason = match status.code() {
                        Some(2) => "файл недоступний",
                        Some(3) => "аудіо не відкрилося або не містить звуку",
                        Some(4) => "перевищено час відтворення",
                        _ => "помилка програвача",
                    };
                    report(format!("{description}: {reason} ({status})"), false);
                }
                Err(err) => {
                    report(
                        format!("{description}: не вдалося перевірити програвач: {err}"),
                        false,
                    );
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            false
        });
    }

    pub fn stop_all(&mut self) -> usize {
        let count = self.children.len();
        for (child, _) in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.children.clear();
        count
    }

    pub fn active(&self) -> usize {
        self.children.len()
    }
}

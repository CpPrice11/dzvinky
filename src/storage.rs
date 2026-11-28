//! Файли застосунку: розклад, звуки, резервні копії, журнал.

use crate::model::Config;
use chrono::{Local, NaiveDateTime};
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_BACKUPS: usize = 60;
pub const AUDIO_EXT: [&str; 6] = ["mp3", "wav", "ogg", "m4a", "aac", "flac"];

const PLAY_PS1: &str = include_str!("../play.ps1");
pub const PLAYER_SCRIPT: &str = "play-stage1.ps1";
const DEFAULT_SOUND: &[u8] = include_bytes!("../assets/dzvinok.wav");

#[derive(Clone, Debug)]
pub struct SoundInfo {
    pub name: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub name: String,
    pub size: u64,
    pub label: String,
}

pub struct Storage {
    pub base: PathBuf,
    pub dir_sounds: PathBuf,
    pub dir_data: PathBuf,
    pub dir_backups: PathBuf,
    pub dir_logs: PathBuf,
}

impl Storage {
    pub fn new(base: PathBuf) -> Self {
        let storage = Self {
            dir_sounds: base.join("sounds"),
            dir_data: base.join("data"),
            dir_backups: base.join("backups"),
            dir_logs: base.join("logs"),
            base,
        };

        let _ = fs::create_dir_all(&storage.dir_sounds);
        let _ = fs::create_dir_all(&storage.dir_data);
        let _ = fs::create_dir_all(&storage.dir_backups);
        let _ = fs::create_dir_all(&storage.dir_logs);

        // Скрипт відтворення завжди поруч із застосунком.
        let script = storage.base.join(PLAYER_SCRIPT);
        if !script.exists() {
            let _ = fs::write(&script, PLAY_PS1);
        }

        // Демонстраційний дзвін, щоб було що перевірити одразу.
        let default_sound = storage.dir_sounds.join("dzvinok.wav");
        if !default_sound.exists() && storage.sounds().is_empty() {
            let _ = fs::write(&default_sound, DEFAULT_SOUND);
        }

        storage
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir_data.join("schedule.json")
    }

    pub fn load(&self) -> Config {
        let path = self.config_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return Config::default();
        };
        match decode_config(&text) {
            Ok(cfg) => cfg,
            Err(err) => {
                // Не втрачаємо пошкоджений файл — відкладаємо його в backups/.
                let broken = self
                    .dir_backups
                    .join(format!("broken-{}.json", stamp()));
                let _ = fs::copy(&path, &broken);
                self.log_file(&format!("помилка читання schedule.json: {err}"));
                Config::default()
            }
        }
    }

    pub fn save(&self, cfg: &Config) -> Result<(), String> {
        let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        let tmp = self.dir_data.join("schedule.json.tmp");
        fs::write(&tmp, text.as_bytes()).map_err(|e| format!("{e}"))?;
        fs::rename(&tmp, self.config_path()).map_err(|e| format!("{e}"))?;
        Ok(())
    }

    /// Створює резервну копію. `force = false` не дублює ідентичну копію.
    pub fn backup(&self, cfg: &Config, force: bool) -> Result<bool, String> {
        let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;

        if !force {
            if let Some(newest) = self.backups().first() {
                let previous = fs::read_to_string(self.dir_backups.join(&newest.name)).unwrap_or_default();
                if previous == text {
                    return Ok(false);
                }
            }
        }

        let name = format!("schedule-{}.json", stamp());
        fs::write(self.dir_backups.join(name), text.as_bytes()).map_err(|e| format!("{e}"))?;
        self.rotate_backups();
        Ok(true)
    }

    fn rotate_backups(&self) {
        for old in self.backups().into_iter().skip(MAX_BACKUPS) {
            let _ = fs::remove_file(self.dir_backups.join(old.name));
        }
    }

    pub fn backup_path(&self, name: &str) -> Result<PathBuf, String> {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || !name.ends_with(".json")
        {
            return Err("Некоректна назва копії".into());
        }
        let path = self.dir_backups.join(name);
        if !path.exists() {
            return Err("Копію не знайдено".into());
        }
        Ok(path)
    }

    pub fn restore(&self, name: &str) -> Result<Config, String> {
        let path = self.backup_path(name)?;
        let text = fs::read_to_string(&path).map_err(|e| format!("{e}"))?;
        decode_config(&text).map_err(|e| format!("Некоректний файл копії: {e}"))
    }

    pub fn delete_backup(&self, name: &str) -> Result<(), String> {
        let path = self.backup_path(name)?;
        fs::remove_file(path).map_err(|e| format!("{e}"))
    }

    pub fn backups(&self) -> Vec<BackupInfo> {
        let mut list = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.dir_backups) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".json") {
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                let label = backup_label(&name);
                list.push(BackupInfo { name, size, label });
            }
        }
        list.sort_by(|a, b| b.name.cmp(&a.name));
        list
    }

    pub fn sounds(&self) -> Vec<SoundInfo> {
        let mut list = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.dir_sounds) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if !is_audio(&name) {
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                list.push(SoundInfo { name, size });
            }
        }
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        list
    }

    pub fn sound_path(&self, name: &str) -> Option<PathBuf> {
        let safe = sanitize_audio_name(name)?;
        let path = self.dir_sounds.join(safe);
        path.is_file().then_some(path)
    }

    pub fn import_sound(&self, from: &Path) -> Result<String, String> {
        let name = from
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or("Не вдалось визначити ім’я файлу")?;
        let safe = sanitize_audio_name(&name).ok_or("Дозволені файли: mp3, wav, ogg, m4a, aac, flac")?;
        fs::copy(from, self.dir_sounds.join(&safe)).map_err(|e| format!("{e}"))?;
        Ok(safe)
    }

    pub fn delete_sound(&self, name: &str) -> Result<(), String> {
        let path = self.sound_path(name).ok_or("Файл не знайдено")?;
        fs::remove_file(path).map_err(|e| format!("{e}"))
    }

    pub fn export(&self, cfg: &Config, to: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        fs::write(to, text.as_bytes()).map_err(|e| format!("{e}"))
    }

    pub fn import_config(&self, from: &Path) -> Result<Config, String> {
        let text = fs::read_to_string(from).map_err(|e| format!("{e}"))?;
        decode_config(&text).map_err(|e| format!("Некоректний файл розкладу: {e}"))
    }

    pub fn log_file(&self, message: &str) {
        append_log(&self.dir_logs, message);
    }
}

pub(crate) fn decode_config(text: &str) -> Result<Config, String> {
    let mut cfg: Config = serde_json::from_str(text).map_err(|err| err.to_string())?;
    cfg.normalize();
    cfg.validate_exceptions()?;
    Ok(cfg)
}

#[test]
fn imported_exceptions_are_sorted_and_cannot_overlap() {
    let unsorted = r#"{
        "exceptions": [
            {"from":"2026-12-02","through":"2026-12-02","mode":"short"},
            {"from":"2026-11-30","through":"2026-12-01","mode":"silent"}
        ]
    }"#;
    let config = decode_config(unsorted).unwrap();
    let date = NaiveDateTime::parse_from_str("2026-11-30 00:00", "%Y-%m-%d %H:%M").unwrap().date();
    assert_eq!(config.mode_at(date), crate::model::DayMode::Silent);
    let overlap = unsorted.replace(r#""through":"2026-12-01""#, r#""through":"2026-12-02""#);
    assert!(decode_config(&overlap).is_err());
}

pub(crate) fn append_log(dir: &Path, message: &str) {
    use std::io::Write;
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let line = format!("[{}] {message}\n", Local::now().format("%d.%m.%Y %H:%M:%S"));
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(dir.join("bells.log")) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn is_audio(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    AUDIO_EXT.contains(&ext.as_str())
}

pub fn sanitize_audio_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base.starts_with('.') || !is_audio(base) {
        return None;
    }
    if base
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (c as u32) < 32)
    {
        return None;
    }
    Some(base.to_string())
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} КБ", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} МБ", bytes as f64 / 1024.0 / 1024.0)
    }
}

fn stamp() -> String {
    Local::now().format("%Y%m%d-%H%M%S-%3f").to_string()
}

fn backup_label(name: &str) -> String {
    let core = name
        .trim_start_matches("schedule-")
        .trim_end_matches(".json");
    let core = core.get(0..15).unwrap_or(core);
    NaiveDateTime::parse_from_str(core, "%Y%m%d-%H%M%S")
        .map(|d| d.format("%d.%m.%Y, %H:%M:%S").to_string())
        .unwrap_or_else(|_| name.to_string())
}

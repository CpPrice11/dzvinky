//! Перенесення розкладу та бібліотеки звуків одним ZIP-файлом.

use crate::model::Config;
use crate::storage::{decode_config, sanitize_audio_name, Storage};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempDir};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const MANIFEST: &str = r#"{"format":"dzvinky-backup","version":1}"#;
const MAX_ENTRIES: usize = 4096;
const MAX_CONFIG: u64 = 8 * 1024 * 1024;
const MAX_SOUND: u64 = 256 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct PreparedBundle {
    pub config: Config,
    pub missing: Vec<String>,
    sounds: BTreeMap<String, (String, PathBuf)>,
    _staging: TempDir,
}

impl PreparedBundle {
    pub fn sound_count(&self) -> usize {
        self.sounds.len()
    }

    pub fn restore(mut self, storage: &Storage, current: &Config) -> Result<Config> {
        storage.backup(current, true)?;
        let mut created = Vec::new();
        let apply = (|| {
            let mut names = BTreeMap::new();
            for (key, (name, staged)) in &self.sounds {
                let installed = install_sound(&storage.dir_sounds, name, staged, &mut created)?;
                names.insert(key, installed);
            }
            for bell in self.config.all_bells_mut() {
                if let Some(name) = sanitize_audio_name(&bell.sound) {
                    if let Some(installed) = names.get(&name.to_lowercase()) {
                        bell.sound = installed.clone();
                    }
                }
            }
            self.config.sanitize();
            storage.save(&self.config)?;
            Ok(self.config)
        })();
        if apply.is_err() {
            for path in created {
                let _ = fs::remove_file(path);
            }
        }
        apply
    }
}

pub fn export(storage: &Storage, config: &Config, destination: &Path) -> Result<usize> {
    let parent = destination.parent().ok_or("Некоректний шлях до пакета")?;
    let mut output = NamedTempFile::new_in(parent)?;
    let mut zip = ZipWriter::new(output.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let schedule = serde_json::to_vec_pretty(config)?;
    if schedule.len() as u64 > MAX_CONFIG {
        return Err("Розклад завеликий для пакета".into());
    }
    zip.start_file("manifest.json", options)?;
    zip.write_all(MANIFEST.as_bytes())?;
    zip.start_file("schedule.json", options)?;
    zip.write_all(&schedule)?;

    let sounds = storage.sounds();
    if sounds.len() + 2 > MAX_ENTRIES {
        return Err("Забагато аудіофайлів для пакета".into());
    }
    let mut bytes = schedule.len() as u64 + MANIFEST.len() as u64;
    let mut names = BTreeSet::new();
    for sound in &sounds {
        if !valid_sound_name(&sound.name) || !names.insert(sound.name.to_lowercase()) {
            return Err(format!("Некоректна або повторна назва звуку «{}»", sound.name).into());
        }
        let mut file = File::open(storage.dir_sounds.join(&sound.name))?;
        let limit = MAX_SOUND.min(MAX_TOTAL.saturating_sub(bytes));
        zip.start_file(format!("sounds/{}", sound.name), options)?;
        bytes += copy_limited(&mut file, &mut zip, limit)?;
    }
    zip.finish()?;
    output.as_file().sync_all()?;
    output.persist(destination)?;
    Ok(sounds.len())
}

pub fn prepare(storage: &Storage, source: &Path) -> Result<PreparedBundle> {
    let mut zip = ZipArchive::new(File::open(source)?)?;
    if zip.len() > MAX_ENTRIES {
        return Err("У пакеті забагато файлів".into());
    }

    let staging = tempfile::tempdir_in(&storage.dir_data)?;
    let mut manifest = None;
    let mut schedule = None;
    let mut sounds = BTreeMap::new();
    let mut bytes = 0;

    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name().to_owned();
        if !entry.is_file() || entry.is_symlink() {
            return Err(format!("Непідтримуваний запис у пакеті «{name}»").into());
        }
        let available = MAX_TOTAL.saturating_sub(bytes);
        match name.as_str() {
            "manifest.json" if manifest.is_none() => {
                let mut data = Vec::new();
                bytes += copy_limited(&mut entry, &mut data, available.min(1024))?;
                manifest = Some(data);
            }
            "schedule.json" if schedule.is_none() => {
                let mut data = Vec::new();
                bytes += copy_limited(&mut entry, &mut data, available.min(MAX_CONFIG))?;
                schedule = Some(data);
            }
            _ => {
                let sound = name
                    .strip_prefix("sounds/")
                    .filter(|name| valid_sound_name(name))
                    .ok_or_else(|| format!("Некоректний або повторний шлях у пакеті «{name}»"))?;
                let key = sound.to_lowercase();
                if sounds.contains_key(&key) {
                    return Err(format!("Повторна назва звуку «{sound}»").into());
                }
                let target = staging.path().join(index.to_string());
                let mut file = File::create(&target)?;
                bytes += copy_limited(&mut entry, &mut file, available.min(MAX_SOUND))?;
                sounds.insert(key, (sound.to_string(), target));
            }
        }
    }

    if manifest.as_deref() != Some(MANIFEST.as_bytes()) {
        return Err("Невідомий формат або версія пакета «Шкільні дзвінки»".into());
    }
    let schedule = schedule.ok_or("У пакеті відсутній розклад")?;
    let config = decode_config(std::str::from_utf8(&schedule)?)?;
    let missing = config
        .all_bells()
        .filter_map(|bell| {
            (!bell.sound.is_empty()
                && sanitize_audio_name(&bell.sound)
                    .is_none_or(|name| !sounds.contains_key(&name.to_lowercase())))
            .then_some(bell.sound.clone())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(PreparedBundle {
        config,
        missing,
        sounds,
        _staging: staging,
    })
}

fn copy_limited(input: &mut impl Read, output: &mut impl Write, limit: u64) -> Result<u64> {
    let copied = io::copy(&mut input.take(limit + 1), output)?;
    if copied > limit {
        return Err("Перевищено допустимий розмір пакета або файлу".into());
    }
    Ok(copied)
}

fn valid_sound_name(name: &str) -> bool {
    let reserved = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            reserved.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    !device && sanitize_audio_name(name).as_deref() == Some(name) && name.contains('.')
}

fn install_sound(
    dir: &Path,
    name: &str,
    staged: &Path,
    created: &mut Vec<PathBuf>,
) -> Result<String> {
    let (stem, extension) = name.rsplit_once('.').ok_or("Аудіофайл без розширення")?;
    let mut suffix = 0;
    loop {
        let candidate = if suffix == 0 {
            name.to_string()
        } else {
            let short: String = stem.chars().take(100).collect();
            format!("{short} ({suffix}).{extension}")
        };
        let path = dir.join(&candidate);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                created.push(path);
                io::copy(&mut File::open(staged)?, &mut file)?;
                file.sync_all()?;
                return Ok(candidate);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists || path.is_dir() => {
                if path.is_file() && same_contents(&path, staged)? {
                    return Ok(candidate);
                }
                suffix += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn same_contents(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = BufReader::new(File::open(left)?);
    let mut right = BufReader::new(File::open(right)?);
    if left.get_ref().metadata()?.len() != right.get_ref().metadata()?.len() {
        return Ok(false);
    }
    use std::io::BufRead;
    loop {
        let a = left.fill_buf()?;
        let b = right.fill_buf()?;
        let n = a.len().min(b.len());
        if n == 0 {
            return Ok(a.is_empty() && b.is_empty());
        }
        if a[..n] != b[..n] {
            return Ok(false);
        }
        left.consume(n);
        right.consume(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DateException, DayMode};
    use chrono::NaiveDate;

    #[test]
    fn package_round_trip_preserves_modes_and_never_overwrites_a_sound() {
        let work = tempfile::tempdir().unwrap();
        let source = Storage::new(work.path().join("source"));
        let destination = Storage::new(work.path().join("destination"));
        let name = "Шкільний.wav";
        fs::write(source.dir_sounds.join(name), b"source wav").unwrap();
        fs::write(destination.dir_sounds.join(name), b"destination wav").unwrap();

        let mut config = Config::default();
        config.bells[0].sound = name.into();
        config.short_bells = vec![config.bells[0].clone()];
        config.short_bells[0].time = "08:00".into();
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        config.exceptions.push(DateException {
            from: date,
            through: date,
            mode: DayMode::Short,
        });

        let archive = work.path().join("backup.zip");
        assert_eq!(export(&source, &config, &archive).unwrap(), 2);
        let preview = prepare(&destination, &archive).unwrap();
        assert!(preview.missing.is_empty());
        assert!(destination.backups().is_empty());
        assert!(destination.sounds().iter().all(|s| !s.name.contains("(1)")));
        let current = Config::default();
        let restored = preview.restore(&destination, &current).unwrap();
        assert_eq!(restored.mode_at(date), DayMode::Short);
        assert_eq!(restored.bells[0].sound, "Шкільний (1).wav");
        assert_eq!(restored.short_bells[0].sound, restored.bells[0].sound);
        assert_eq!(
            fs::read(destination.dir_sounds.join(name)).unwrap(),
            b"destination wav"
        );
        assert_eq!(
            fs::read(destination.dir_sounds.join(&restored.bells[0].sound)).unwrap(),
            b"source wav"
        );
        assert_eq!(destination.load().bells[0].sound, restored.bells[0].sound);
        assert_eq!(destination.backups().len(), 1);

        let again = prepare(&destination, &archive)
            .unwrap()
            .restore(&destination, &restored)
            .unwrap();
        assert_eq!(again.bells[0].sound, restored.bells[0].sound);
        assert_eq!(destination.sounds().len(), 3);
    }

    #[test]
    fn rejected_package_cannot_create_files_in_sound_library() {
        let work = tempfile::tempdir().unwrap();
        let storage = Storage::new(work.path().join("project"));
        let path = work.path().join("invalid.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("sounds/../outside.wav", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"wave").unwrap();
        zip.finish().unwrap();
        assert!(prepare(&storage, &path).is_err());
        assert_eq!(storage.sounds().len(), 1);
        assert!(!storage.base.join("outside.wav").exists());
    }

    #[test]
    fn restoring_to_an_unwritable_schedule_removes_new_sound_files() {
        let work = tempfile::tempdir().unwrap();
        let source = Storage::new(work.path().join("source"));
        let destination = Storage::new(work.path().join("destination"));
        fs::write(source.dir_sounds.join("extra.wav"), b"source audio").unwrap();
        fs::create_dir(destination.config_path()).unwrap();
        let archive = work.path().join("backup.zip");
        let cfg = Config::default();
        export(&source, &cfg, &archive).unwrap();
        assert!(prepare(&destination, &archive)
            .unwrap()
            .restore(&destination, &cfg)
            .is_err());
        assert_eq!(destination.sounds().len(), 1);
        assert_eq!(destination.backups().len(), 1);
    }
}

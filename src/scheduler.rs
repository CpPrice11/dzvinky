//! Планування та відтворення у фоновому потоці, незалежно від вікна.

use crate::model::{self, Bell, Config};
use crate::player::Player;
use crate::storage::Storage;
use chrono::{DateTime, Local, Timelike};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const LAST_PLAY_SECOND: u32 = 20;
const MAX_MISSED_MINUTES: i64 = 24 * 60;

pub(crate) struct Event {
    pub time: String,
    pub text: String,
    pub ok: bool,
}

enum Command {
    Schedule(Config),
    Play {
        sound: String,
        volume: u8,
        label: String,
    },
    Stop,
    Shutdown,
}

#[derive(Clone, Copy)]
enum Outcome {
    Info,
    Success,
    Error,
}

pub(crate) struct Scheduler {
    commands: mpsc::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
    active: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Scheduler {
    pub fn new(storage: Arc<Storage>, config: Config) -> io::Result<Self> {
        let (commands, receive) = mpsc::channel();
        let (report, events) = mpsc::channel();
        let active = Arc::new(AtomicUsize::new(0));
        let worker_active = Arc::clone(&active);
        let thread = thread::Builder::new()
            .name("bell-scheduler".into())
            .spawn(move || run(&storage, config, receive, report, &worker_active))?;
        Ok(Self {
            commands,
            events,
            active,
            thread: Some(thread),
        })
    }

    pub fn update(&self, config: &Config) {
        let _ = self.commands.send(Command::Schedule(config.clone()));
    }

    pub fn play(&self, sound: &str, volume: u8, label: &str) {
        let _ = self.commands.send(Command::Play {
            sound: sound.into(),
            volume,
            label: label.into(),
        });
    }

    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    pub fn shutdown(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.commands.send(Command::Shutdown);
            let _ = thread.join();
        }
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(
    storage: &Storage,
    mut config: Config,
    commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<Event>,
    active: &AtomicUsize,
) {
    let report = |text, outcome| {
        let level = match outcome {
            Outcome::Info => "INFO",
            Outcome::Success => "OK",
            Outcome::Error => "ERR",
        };
        storage.log_file(&format!("{level} {text}"));
        let _ = events.send(Event {
            time: Local::now().format("%H:%M:%S").to_string(),
            text,
            ok: !matches!(outcome, Outcome::Error),
        });
    };
    let mut player = Player::new(storage.base.clone());
    let mut checked_at = None;
    let mut handled = BTreeSet::new();
    let mut previous_minute = None;

    loop {
        match commands.recv_timeout(POLL_INTERVAL) {
            Ok(Command::Schedule(new_config)) => config = new_config,
            Ok(Command::Play {
                sound,
                volume,
                label,
            }) => {
                play(storage, &mut player, &sound, volume, &label, &report);
            }
            Ok(Command::Stop) => {
                let stopped = player.stop_all();
                report(
                    if stopped > 0 {
                        "Відтворення зупинено".into()
                    } else {
                        "Зараз нічого не грає".into()
                    },
                    Outcome::Info,
                );
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        player.tick(|text, ok| report(text, if ok { Outcome::Success } else { Outcome::Error }));
        let now = Local::now();
        let minute = now.timestamp().div_euclid(60);
        if previous_minute != Some(minute) {
            handled.clear();
            previous_minute = Some(minute);
        }
        if config.settings.enabled {
            for (at, bell, late) in due_bells(&config, checked_at, now) {
                let date = at.date_naive();
                let key = (date, bell.time.clone(), bell.id.clone());
                if !handled.insert(key) {
                    continue;
                }
                let label = if bell.label.trim().is_empty() {
                    "Дзвінок"
                } else {
                    &bell.label
                };
                let title = format!("{} {label}", at.format("%H:%M"));
                match claim(&storage.dir_data, date, bell) {
                    Ok(false) => {}
                    Ok(true) if late => report(
                        format!("{title} пропущено ({})", date.format("%d.%m.%Y")),
                        Outcome::Error,
                    ),
                    Ok(true) => play(
                        storage,
                        &mut player,
                        &bell.sound,
                        bell.volume,
                        &title,
                        &report,
                    ),
                    Err(err) => report(
                        format!("{title} пропущено: помилка журналу запусків: {err}"),
                        Outcome::Error,
                    ),
                }
            }
        }
        checked_at = Some(now);
        active.store(player.active(), Ordering::Relaxed);
    }
    player.stop_all();
    active.store(0, Ordering::Relaxed);
}

fn due_bells(
    config: &Config,
    previous: Option<DateTime<Local>>,
    now: DateTime<Local>,
) -> Vec<(DateTime<Local>, &Bell, bool)> {
    let current = now.timestamp().div_euclid(60);
    let first = previous
        .map(|time| time.timestamp().div_euclid(60).min(current))
        .unwrap_or(current)
        .max(current - MAX_MISSED_MINUTES);
    let mut due = Vec::new();
    for minute in first..=current {
        let Some(at) = DateTime::from_timestamp(minute * 60, 0) else {
            continue;
        };
        let at = at.with_timezone(&Local);
        if config.blocks_bell(at) {
            continue;
        }
        let day = model::our_day(at.date_naive());
        let minutes = at.hour() * 60 + at.minute();
        let late = minute < current || now.second() > LAST_PLAY_SECOND;
        let mode = config.mode_at(at.date_naive());
        for bell in config.bells_for_mode(mode) {
            if bell.enabled && bell.days.contains(&day) && bell.minutes() == Some(minutes) {
                due.push((at, bell, late));
            }
        }
    }
    due
}

/// Записує рішення до запуску звуку. Після аварійного завершення повтор не відбудеться.
fn claim(dir: &Path, date: chrono::NaiveDate, bell: &Bell) -> io::Result<bool> {
    let path = dir.join(format!("bell-runs-{}.json", date.format("%Y%m%d")));
    let mut runs: BTreeSet<(String, String)> = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
        Err(err) => return Err(err),
    };
    if !runs.insert((bell.time.clone(), bell.id.clone())) {
        return Ok(false);
    }
    let temp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&temp)?;
        serde_json::to_writer(&mut file, &runs)?;
        file.flush()?;
        file.sync_all()?;
    }
    fs::rename(temp, path)?;
    Ok(true)
}

fn play(
    storage: &Storage,
    player: &mut Player,
    sound: &str,
    volume: u8,
    label: &str,
    report: &impl Fn(String, Outcome),
) {
    let title = if label.trim().is_empty() {
        "Дзвінок"
    } else {
        label
    };
    if sound.is_empty() {
        report(format!("{title}: не вибрано звук"), Outcome::Error);
        return;
    }
    let Some(path) = storage.sound_path(sound) else {
        report(
            format!("{title}: файл {sound} не знайдено у sounds/"),
            Outcome::Error,
        );
        return;
    };
    let description = format!("{title} — {sound}");
    match player.play(&path, volume, description.clone()) {
        Ok(()) => report(format!("Запущено програвач: {description}"), Outcome::Info),
        Err(err) => report(format!("{description}: {err}"), Outcome::Error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DateException, DayMode};
    use chrono::TimeZone;

    #[test]
    fn late_bells_are_reported_without_replay() {
        let start = Local.with_ymd_and_hms(2026, 11, 23, 8, 30, 0).unwrap();
        let mut config = Config::default();
        let first = &mut config.bells[0];
        first.enabled = true;
        first.time = "08:30".into();
        first.days = vec![model::our_day(start.date_naive())];
        config.bells.truncate(1);

        assert!(!due_bells(&config, None, start)[0].2);
        let late = start + chrono::Duration::seconds(21);
        assert!(due_bells(&config, None, late)[0].2);
        let resumed = start + chrono::Duration::minutes(2);
        let previous = Some(start - chrono::Duration::seconds(1));
        let missed = due_bells(&config, previous, resumed);
        assert_eq!(missed.len(), 1);
        assert!(missed[0].2);
        assert!(due_bells(&config, None, resumed).is_empty());
    }

    #[test]
    fn a_run_is_claimed_once_even_after_reopening_its_file() {
        let dir = std::env::temp_dir().join(model::new_id());
        fs::create_dir(&dir).unwrap();
        let next_day = |date: chrono::NaiveDate| date.succ_opt().unwrap();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let config = Config::default();
        assert!(claim(&dir, date, &config.bells[0]).unwrap());
        assert!(claim(&dir, date, &config.bells[1]).unwrap());
        assert!(!claim(&dir, date, &config.bells[0]).unwrap());
        assert!(!claim(&dir, date, &config.bells[1]).unwrap());
        assert!(claim(&dir, next_day(date), &config.bells[0]).unwrap());
        fs::remove_file(dir.join("bell-runs-20261123.json")).unwrap();
        fs::remove_file(dir.join("bell-runs-20261124.json")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn worker_uses_each_dates_profile_across_midnight() {
        let monday = Local.with_ymd_and_hms(2026, 11, 23, 23, 59, 0).unwrap();
        let tuesday = Local.with_ymd_and_hms(2026, 11, 24, 0, 0, 0).unwrap();
        let mut config = Config::default();
        config.bells.truncate(1);
        config.bells[0].time = "23:59".into();
        config.bells[0].enabled = true;
        let mut short_bell = config.bells[0].clone();
        short_bell.time = "00:00".into();
        config.short_bells.push(short_bell);
        config.exceptions.push(DateException {
            from: tuesday.date_naive(),
            through: tuesday.date_naive(),
            mode: DayMode::Short,
        });

        let due = due_bells(&config, Some(monday), tuesday);
        assert_eq!(due.len(), 2);
        assert_eq!(due[0].1.time, "23:59");
        assert!(due[0].2);
        assert_eq!(due[1].1.time, "00:00");
        assert!(!due[1].2);

        config.exceptions[0].mode = DayMode::Silent;
        assert!(due_bells(&config, None, tuesday).is_empty());
    }

    #[test]
    fn pause_skips_bells_and_resumes_at_the_selected_minute() {
        let first = Local.with_ymd_and_hms(2026, 11, 23, 8, 30, 0).unwrap();
        let second = first + chrono::Duration::minutes(45);
        let mut config = Config::default();
        for bell in &mut config.bells {
            bell.enabled = true;
        }
        let paused_at = first + chrono::Duration::seconds(2);
        config.set_pause_until(paused_at, second.to_utc());
        let restored: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(restored.paused_until(paused_at), Some(second));
        assert_eq!(restored.next_bell(paused_at).unwrap().1, second);
        assert!(due_bells(&restored, Some(first), paused_at).is_empty());
        let due = due_bells(&restored, Some(first), second);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, second);
        assert!(!due[0].2);

        let cancelled = paused_at + chrono::Duration::seconds(1);
        config.set_pause_until(cancelled, cancelled.to_utc());
        assert!(config.paused_until(cancelled).is_none());
        assert!(due_bells(&config, Some(first), cancelled).is_empty());
    }

    #[test]
    fn manual_bell_reaches_the_player_during_a_pause() {
        let dir = std::env::temp_dir().join(model::new_id());
        let storage = Arc::new(Storage::new(dir.clone()));
        let now = Local::now();
        let mut cfg = Config::default();
        cfg.settings.enabled = false;
        cfg.set_pause_until(now, (now + chrono::Duration::minutes(5)).to_utc());
        let mut scheduler = Scheduler::new(storage, cfg).unwrap();
        scheduler.play("missing.wav", 85, "Ручний дзвінок");
        let event = scheduler
            .events
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        scheduler.shutdown();
        fs::remove_dir_all(dir).unwrap();
        assert!(!event.ok);
        assert!(event.text.contains("Ручний дзвінок"));
        assert!(event.text.contains("missing.wav"));
    }
}

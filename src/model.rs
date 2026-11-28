//! Модель розкладу дзвінків. Формат JSON сумісний з веб-версією застосунку.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

/// (день тижня як у JS: 0 = Нд, 1 = Пн … 6 = Сб, підпис)
pub const WEEK: [(u8, &str); 7] = [
    (1, "Пн"),
    (2, "Вт"),
    (3, "Ср"),
    (4, "Чт"),
    (5, "Пт"),
    (6, "Сб"),
    (0, "Нд"),
];

pub const WEEKDAYS_FULL: [&str; 7] = [
    "понеділок",
    "вівторок",
    "середа",
    "четвер",
    "п’ятниця",
    "субота",
    "неділя",
];

pub const MONTHS: [&str; 12] = [
    "січня",
    "лютого",
    "березня",
    "квітня",
    "травня",
    "червня",
    "липня",
    "серпня",
    "вересня",
    "жовтня",
    "листопада",
    "грудня",
];

fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}
fn default_volume() -> u8 {
    85
}
fn weekdays() -> Vec<u8> {
    vec![1, 2, 3, 4, 5]
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn new_id() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("b{ms}{n}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pause {
    pub from: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Тема оформлення: "auto" | "light" | "dark". Порожнє значення = auto.
    #[serde(default)]
    pub theme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<Pause>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            theme: "auto".into(),
            pause: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bell {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub sound: String,
    #[serde(default = "weekdays")]
    pub days: Vec<u8>,
    #[serde(default = "default_volume")]
    pub volume: u8,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub pair: Option<String>,
}

impl Bell {
    pub fn minutes(&self) -> Option<u32> {
        parse_time(&self.time).map(|(h, m)| h * 60 + m)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayMode {
    #[default]
    Regular,
    Short,
    Silent,
}

impl DayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Regular => "Звичайний",
            Self::Short => "Скорочений",
            Self::Silent => "Без дзвінків",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateException {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub mode: DayMode,
}

impl DateException {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.from <= other.through && other.from <= self.through
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub bells: Vec<Bell>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub short_bells: Vec<Bell>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<DateException>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            settings: Settings::default(),
            short_bells: Vec::new(),
            exceptions: Vec::new(),
            bells: vec![
                Bell {
                    id: "demo-1".into(),
                    time: "08:30".into(),
                    label: "1 урок".into(),
                    sound: "dzvinok.wav".into(),
                    days: weekdays(),
                    volume: 85,
                    enabled: false,
                    kind: "start".into(),
                    pair: Some("demo-pair-1".into()),
                },
                Bell {
                    id: "demo-2".into(),
                    time: "09:15".into(),
                    label: "1 урок".into(),
                    sound: "dzvinok.wav".into(),
                    days: weekdays(),
                    volume: 85,
                    enabled: false,
                    kind: "end".into(),
                    pair: Some("demo-pair-1".into()),
                },
            ],
        }
    }
}

impl Config {
    pub fn paused_until(&self, now: DateTime<Local>) -> Option<DateTime<Local>> {
        let pause = self.settings.pause.as_ref()?;
        (pause.from <= now && now < pause.until).then(|| pause.until.with_timezone(&Local))
    }

    pub fn set_pause_until(&mut self, now: DateTime<Local>, until: DateTime<Utc>) {
        let from = match &self.settings.pause {
            Some(pause) if now < pause.until && now >= pause.from => pause.from,
            _ => now.to_utc(),
        };
        self.settings.pause = Some(Pause { from, until });
    }

    pub fn blocks_bell(&self, scheduled_at: DateTime<Local>) -> bool {
        self.settings.pause.as_ref().is_some_and(|pause| {
            // Блокувати також запуск, який ще очікує в межах хвилини початку паузи.
            pause.from < pause.until
                && scheduled_at.timestamp().div_euclid(60) >= pause.from.timestamp().div_euclid(60)
                && scheduled_at < pause.until
        })
    }

    pub fn all_bells(&self) -> impl Iterator<Item = &Bell> {
        self.bells.iter().chain(&self.short_bells)
    }

    pub fn all_bells_mut(&mut self) -> impl Iterator<Item = &mut Bell> {
        self.bells.iter_mut().chain(&mut self.short_bells)
    }

    pub fn bells_for_mode(&self, mode: DayMode) -> &[Bell] {
        match mode {
            DayMode::Regular => &self.bells,
            DayMode::Short => &self.short_bells,
            DayMode::Silent => &[],
        }
    }

    pub fn mode_at(&self, date: NaiveDate) -> DayMode {
        self.schedule_span(date).0
    }

    /// Режим у задану дату та перша дата наступного відрізка календаря.
    fn schedule_span(&self, date: NaiveDate) -> (DayMode, Option<NaiveDate>) {
        for rule in &self.exceptions {
            if date < rule.from {
                return (DayMode::Regular, Some(rule.from));
            }
            if date <= rule.through {
                return (rule.mode, rule.through.succ_opt());
            }
        }
        (DayMode::Regular, None)
    }

    pub fn next_bell(&self, now: DateTime<Local>) -> Option<(&Bell, DateTime<Local>)> {
        if !self.settings.enabled {
            return None;
        }
        let mut date = self.paused_until(now).unwrap_or(now).date_naive();
        loop {
            let (mode, next_span) = self.schedule_span(date);
            let bells = self.bells_for_mode(mode);
            // У межах одного режиму розклад повторюється щотижня.
            if mode != DayMode::Silent {
                for _ in 0..8 {
                    if next_span.is_some_and(|boundary| date >= boundary) {
                        break;
                    }
                    let day = our_day(date);
                    let next = bells
                        .iter()
                        .filter_map(|bell| {
                            if !bell.enabled || !bell.days.contains(&day) {
                                return None;
                            }
                            let (hour, minute) = parse_time(&bell.time)?;
                            let naive = date.and_hms_opt(hour, minute, 0)?;
                            let at = Local.from_local_datetime(&naive).earliest()?;
                            (at > now && !self.blocks_bell(at)).then_some((bell, at))
                        })
                        .min_by_key(|(_, at)| *at);
                    if next.is_some() {
                        return next;
                    }
                    date = date.succ_opt()?;
                }
            }
            date = next_span?;
        }
    }

    pub fn validate_exceptions(&self) -> Result<(), &'static str> {
        if self.exceptions.iter().any(|rule| rule.from > rule.through) {
            return Err("Дата завершення винятку передує даті початку");
        }
        if self
            .exceptions
            .windows(2)
            .any(|pair| pair[0].overlaps(&pair[1]))
        {
            return Err("Винятки в календарі перекриваються");
        }
        Ok(())
    }

    /// Повне впорядкування: використовується при завантаженні та імпорті.
    pub fn normalize(&mut self) {
        self.settings.theme = match self.settings.theme.trim().to_ascii_lowercase().as_str() {
            "light" => "light".into(),
            "dark" => "dark".into(),
            _ => "auto".into(),
        };
        self.exceptions.sort_by_key(|rule| rule.from);
        for bell in self.all_bells_mut() {
            if bell.id.trim().is_empty() {
                bell.id = new_id();
            }
            bell.time = bell.time.trim().chars().take(5).collect();
            bell.label = bell.label.trim().to_string();
            bell.sound = bell.sound.trim().to_string();
            bell.volume = bell.volume.min(100);
            bell.days.retain(|d| *d <= 6);
            bell.days.sort();
            bell.days.dedup();
            if bell.days.is_empty() {
                bell.days = weekdays();
            }
            bell.days.sort_by_key(|d| (*d + 6) % 7);
            // Тип дзвінка: початок / кінець / невизначено.
            bell.kind = match bell.kind.trim().to_lowercase().as_str() {
                "start" | "початок" => "start".into(),
                "end" | "кінець" => "end".into(),
                _ => String::new(),
            };
        }
        sort_bells(&mut self.bells);
        sort_bells(&mut self.short_bells);
    }

    /// Легка перевірка перед збереженням — не чіпає текст, який зараз редагують.
    pub fn sanitize(&mut self) {
        for bell in self.all_bells_mut() {
            if bell.id.trim().is_empty() {
                bell.id = new_id();
            }
            bell.volume = bell.volume.min(100);
            bell.days.retain(|d| *d <= 6);
            bell.days.sort();
            bell.days.dedup();
            if bell.days.is_empty() {
                bell.days = weekdays();
            }
        }
    }
}

pub fn sort_bells(bells: &mut [Bell]) {
    bells.sort_by_key(|bell| bell.minutes().unwrap_or(u32::MAX));
}

/// Розбір часу у форматі "ГГ:ХХ".
pub fn parse_time(text: &str) -> Option<(u32, u32)> {
    let text = text.trim();
    let (h, m) = text.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let h: u32 = h.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

/// День тижня у нашій нумерації (1 = Пн … 0 = Нд).
pub fn our_day(date: chrono::NaiveDate) -> u8 {
    ((date.weekday().num_days_from_monday() + 1) % 7) as u8
}

pub fn date_uk(now: &DateTime<Local>) -> String {
    let wd = now.weekday().num_days_from_monday() as usize;
    format!(
        "{}, {} {} {} р.",
        WEEKDAYS_FULL[wd],
        now.day(),
        MONTHS[now.month0() as usize],
        now.year()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_time_ok() {
        assert_eq!(parse_time("08:30"), Some((8, 30)));
        assert_eq!(parse_time("23:59"), Some((23, 59)));
        assert!(parse_time("24:00").is_none());
        assert!(parse_time("8:30").is_none());
        assert!(parse_time("ab:cd").is_none());
    }
    #[test]
    fn normalize_dedup_days() {
        let mut cfg = Config::default();
        cfg.bells[0].days = vec![1, 1, 2, 9];
        cfg.normalize();
        assert_eq!(cfg.bells[0].days, vec![1, 2]);
    }

    #[test]
    fn old_json_without_theme() {
        let text = r#"{"version":1,"settings":{"enabled":true},"bells":[]}"#;
        let mut cfg: Config = serde_json::from_str(text).unwrap();
        assert_eq!(cfg.settings.theme, "");
        cfg.normalize();
        assert_eq!(cfg.settings.theme, "auto");
        assert!(cfg.settings.enabled);
        assert!(cfg.short_bells.is_empty());
        assert!(cfg.exceptions.is_empty());
    }

    #[test]
    fn theme_values_are_normalized() {
        let mut cfg = Config::default();
        cfg.settings.theme = " Dark ".into();
        cfg.normalize();
        assert_eq!(cfg.settings.theme, "dark");
        cfg.settings.theme = "щось".into();
        cfg.normalize();
        assert_eq!(cfg.settings.theme, "auto");
    }

    #[test]
    fn short_profile_expires_at_the_end_of_the_selected_date() {
        let monday = Local.with_ymd_and_hms(2026, 11, 23, 7, 0, 0).unwrap();
        let mut cfg = Config::default();
        cfg.bells[0].enabled = true;
        let mut short_bell = cfg.bells[0].clone();
        short_bell.time = "08:00".into();
        cfg.short_bells.push(short_bell);
        cfg.exceptions.push(DateException {
            from: monday.date_naive(),
            through: monday.date_naive(),
            mode: DayMode::Short,
        });
        let json = serde_json::to_string(&cfg).unwrap();
        let cfg: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg.next_bell(monday).unwrap().0.time, "08:00");

        let after_short_bell = monday + chrono::Duration::hours(2);
        let (bell, at) = cfg.next_bell(after_short_bell).unwrap();
        assert_eq!(bell.time, "08:30");
        assert_eq!(at.date_naive(), monday.date_naive().succ_opt().unwrap());
    }

    #[test]
    fn next_bell_jumps_over_a_long_silent_period() {
        let start = Local.with_ymd_and_hms(2026, 11, 23, 7, 0, 0).unwrap();
        let through = NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
        let mut cfg = Config::default();
        cfg.bells[0].enabled = true;
        cfg.exceptions.push(DateException {
            from: start.date_naive(),
            through,
            mode: DayMode::Silent,
        });
        assert_eq!(cfg.mode_at(through), DayMode::Silent);
        let (bell, at) = cfg.next_bell(start).unwrap();
        assert_eq!(bell.time, "08:30");
        assert_eq!(at.date_naive(), through.succ_opt().unwrap());
    }
}

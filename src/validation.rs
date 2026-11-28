//! Перевірки, які допомагають знайти конфлікти в розкладі під час редагування.

use crate::model::{Bell, WEEK};
use std::collections::{BTreeMap, BTreeSet};

pub fn schedule_warnings(bells: &[Bell], sound_exists: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    let mut warnings = vec![Vec::new(); bells.len()];
    let mut slots: BTreeMap<(u32, u8), Vec<usize>> = BTreeMap::new();
    let mut pairs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, bell) in bells.iter().enumerate() {
        if let Some(pair) = bell.pair.as_deref() {
            pairs.entry(pair).or_default().push(index);
        }
        if bell.sound.is_empty() {
            warnings[index].push("Не вибрано звук".into());
        } else if !sound_exists(&bell.sound) {
            warnings[index].push(format!("Відсутній файл «{}»", bell.sound));
        }
        match bell.minutes() {
            Some(minutes) if bell.enabled => {
                for &day in &bell.days {
                    slots.entry((minutes, day)).or_default().push(index);
                }
            }
            None => warnings[index].push(format!("Некоректний час «{}»", bell.time)),
            _ => {}
        }
    }

    let mut collision_days = vec![BTreeSet::new(); bells.len()];
    for ((_, day), indices) in slots {
        if indices.len() > 1 {
            for index in indices {
                collision_days[index].insert(day);
            }
        }
    }
    for (index, days) in collision_days.iter().enumerate() {
        if !days.is_empty() {
            let labels = WEEK
                .iter()
                .filter_map(|(day, label)| days.contains(day).then_some(*label))
                .collect::<Vec<_>>()
                .join(", ");
            warnings[index].push(format!("Збіг часу {} ({labels})", bells[index].time.trim()));
        }
    }

    for indices in pairs.values() {
        let warning = match indices.as_slice() {
            [left, right] => pair_warning(&bells[*left], &bells[*right]),
            _ => Some("Для пари потрібні один початок і один кінець"),
        };
        if let Some(warning) = warning {
            for &index in indices {
                warnings[index].push(warning.into());
            }
        }
    }
    warnings
}

fn pair_warning(left: &Bell, right: &Bell) -> Option<&'static str> {
    let (start, end) = match (left.kind.as_str(), right.kind.as_str()) {
        ("start", "end") => (left, right),
        ("end", "start") => (right, left),
        _ => return Some("Для пари потрібні один початок і один кінець"),
    };
    if start
        .minutes()
        .zip(end.minutes())
        .is_some_and(|(start, end)| start >= end)
    {
        return Some("Кінець уроку має бути пізніше від початку");
    }
    if start.enabled != end.enabled || start.days != end.days {
        return Some("Початок і кінець мають різні дні або стан");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Config;

    #[test]
    fn collisions_require_the_same_weekday_and_an_enabled_bell() {
        let mut bells = Config::default().bells;
        bells[0].enabled = true;
        bells[1].time = bells[0].time.clone();
        assert!(!schedule_warnings(&bells, |_| true)[0]
            .iter()
            .any(|w| w.contains("Збіг")));
        bells[1].enabled = true;
        bells[0].days = vec![1];
        bells[1].days = vec![2];
        assert!(!schedule_warnings(&bells, |_| true)[0]
            .iter()
            .any(|w| w.contains("Збіг")));
        bells[1].days = vec![1];
        let warnings = schedule_warnings(&bells, |_| false);
        assert!(warnings[0]
            .iter()
            .any(|w| w.contains("Збіг часу 08:30 (Пн)")));
        assert!(warnings[0].iter().any(|w| w.contains("Відсутній файл")));
        assert!(warnings[0].iter().any(|w| w.contains("пізніше")));
    }
}

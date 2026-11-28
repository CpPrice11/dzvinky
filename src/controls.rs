//! Керування ручним дзвінком і тимчасовою паузою.

use crate::model;
use crate::storage::SoundInfo;
use crate::theme::pal;
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use eframe::egui::{self, RichText};

pub enum Controls {
    Ring {
        sound: String,
        volume: u8,
    },
    Pause {
        date: String,
        time: String,
        error: Option<&'static str>,
    },
}

pub enum Action {
    Ring(String, u8),
    PauseUntil(DateTime<Utc>),
    Close,
}

impl Controls {
    pub fn ring(sounds: &[SoundInfo], preferred: Option<&str>) -> Self {
        let first = sounds.first().map_or("", |sound| sound.name.as_str());
        let sound = preferred
            .filter(|name| sounds.iter().any(|sound| sound.name == *name))
            .unwrap_or(first);
        Self::Ring {
            sound: sound.into(),
            volume: 85,
        }
    }

    pub fn pause(until: DateTime<Local>) -> Self {
        Self::Pause {
            date: until.format("%d.%m.%Y").to_string(),
            time: until.format("%H:%M").to_string(),
            error: None,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        sounds: &[SoundInfo],
        now: DateTime<Local>,
    ) -> Option<Action> {
        let mut action = None;
        let response = egui::Modal::new(egui::Id::new("bell-controls")).show(ctx, |ui| {
            ui.set_width(370.0);
            match self {
                Self::Ring { sound, volume } => {
                    ui.heading("Подати дзвінок зараз");
                    ui.add_space(8.0);
                    if sounds.is_empty() {
                        ui.label("Додайте аудіофайл у вкладці «Звуки».");
                    } else {
                        egui::ComboBox::from_id_salt("manual-bell-sound")
                            .selected_text(sound.as_str())
                            .show_ui(ui, |ui| {
                                for file in sounds {
                                    ui.selectable_value(sound, file.name.clone(), &file.name);
                                }
                            });
                        ui.add(
                            egui::Slider::new(volume, 0..=100)
                                .text("Гучність")
                                .suffix(" %"),
                        );
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!sound.is_empty(), egui::Button::new("Подати дзвінок"))
                            .clicked()
                        {
                            action = Some(Action::Ring(sound.clone(), *volume));
                        }
                        if ui.button("Скасувати").clicked() {
                            action = Some(Action::Close);
                        }
                    });
                }
                Self::Pause { date, time, error } => {
                    ui.heading("Пауза для автоматичних дзвінків");
                    ui.label("Укажіть, коли вони мають відновитися.");
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Дата");
                        ui.add(
                            egui::TextEdit::singleline(date)
                                .hint_text("ДД.ММ.РРРР")
                                .desired_width(95.0),
                        );
                        ui.label("Час");
                        ui.add(
                            egui::TextEdit::singleline(time)
                                .hint_text("ГГ:ХХ")
                                .desired_width(55.0),
                        );
                    });
                    if let Some(message) = error {
                        ui.label(RichText::new(*message).color(pal(ui).warn_text));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Увімкнути паузу").clicked() {
                            match parse_end(date, time, now) {
                                Ok(until) => action = Some(Action::PauseUntil(until)),
                                Err(message) => *error = Some(message),
                            }
                        }
                        if ui.button("Скасувати").clicked() {
                            action = Some(Action::Close);
                        }
                    });
                }
            }
        });
        if response.should_close() {
            action = Some(Action::Close);
        }
        action
    }
}

fn parse_end(date: &str, time: &str, now: DateTime<Local>) -> Result<DateTime<Utc>, &'static str> {
    let date = NaiveDate::parse_from_str(date.trim(), "%d.%m.%Y")
        .map_err(|_| "Укажіть дату у форматі ДД.ММ.РРРР")?;
    let (hour, minute) = model::parse_time(time).ok_or("Укажіть час у форматі ГГ:ХХ")?;
    let naive = date
        .and_hms_opt(hour, minute, 0)
        .ok_or("Некоректна дата або час")?;
    let until = Local
        .from_local_datetime(&naive)
        .single()
        .ok_or("Виберіть однозначний місцевий час")?;
    if until <= now {
        return Err("Час завершення має бути в майбутньому");
    }
    Ok(until.to_utc())
}

//! Редактор календарних винятків.

use crate::model::{DateException, DayMode};
use crate::theme::pal;
use chrono::NaiveDate;
use eframe::egui::{self, RichText};

pub struct CalendarEditor {
    from: String,
    through: String,
    mode: DayMode,
    editing: Option<usize>,
    error: Option<&'static str>,
}

impl CalendarEditor {
    pub fn new(today: NaiveDate) -> Self {
        Self {
            from: today.format("%d.%m.%Y").to_string(),
            through: String::new(),
            mode: DayMode::Short,
            editing: None,
            error: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        rules: &mut Vec<DateException>,
        today: NaiveDate,
    ) -> bool {
        let palette = pal(ui);
        ui.heading("Календар дзвінків");
        ui.label("Укажіть дати, коли потрібен інший режим. Межі періоду включно.");
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            ui.label("З");
            ui.add(
                egui::TextEdit::singleline(&mut self.from)
                    .hint_text("ДД.ММ.РРРР")
                    .desired_width(95.0),
            );
            ui.label("До");
            ui.add(
                egui::TextEdit::singleline(&mut self.through)
                    .hint_text("Один день")
                    .desired_width(95.0),
            );
            if ui.button("Сьогодні").clicked() {
                self.from = today.format("%d.%m.%Y").to_string();
                self.through.clear();
            }
        });

        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("calendar-mode")
                .selected_text(self.mode.label())
                .show_ui(ui, |ui| {
                    for mode in [DayMode::Short, DayMode::Silent, DayMode::Regular] {
                        ui.selectable_value(&mut self.mode, mode, mode.label());
                    }
                });

            if ui
                .button(if self.editing.is_some() {
                    "Зберегти зміни"
                } else {
                    "Додати виняток"
                })
                .clicked()
            {
                match self.apply(rules) {
                    Ok(()) => {
                        self.editing = None;
                        self.error = None;
                        changed = true;
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            if self.editing.is_some() && ui.button("Скасувати").clicked() {
                *self = Self::new(today);
            }
        });

        if let Some(error) = self.error {
            ui.label(RichText::new(error).color(palette.warn_text));
        }
        ui.add_space(12.0);

        if rules.is_empty() {
            ui.label("Винятків поки немає.");
        }

        let mut remove = None;
        for (index, rule) in rules.iter().enumerate() {
            ui.separator();
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let period = if rule.from == rule.through {
                        rule.from.format("%d.%m.%Y").to_string()
                    } else {
                        format!(
                            "{} – {}",
                            rule.from.format("%d.%m.%Y"),
                            rule.through.format("%d.%m.%Y")
                        )
                    };
                    ui.label(period);
                    ui.label(RichText::new(rule.mode.label()).strong());
                    if (rule.from..=rule.through).contains(&today) {
                        ui.label(RichText::new("Діє сьогодні").color(palette.ok_text));
                    }
                    if ui.button("Редагувати").clicked() {
                        self.from = rule.from.format("%d.%m.%Y").to_string();
                        self.through = if rule.from == rule.through {
                            String::new()
                        } else {
                            rule.through.format("%d.%m.%Y").to_string()
                        };
                        self.mode = rule.mode;
                        self.editing = Some(index);
                        self.error = None;
                    }
                    if ui.button("Видалити").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }

        if let Some(index) = remove {
            rules.remove(index);
            *self = Self::new(today);
            changed = true;
        }
        changed
    }

    fn apply(&self, rules: &mut Vec<DateException>) -> Result<(), &'static str> {
        let from = parse_date(&self.from).ok_or("Укажіть дату початку у форматі ДД.ММ.РРРР")?;
        let through = if self.through.trim().is_empty() {
            from
        } else {
            parse_date(&self.through).ok_or("Укажіть дату завершення у форматі ДД.ММ.РРРР")?
        };
        if through < from {
            return Err("Дата завершення передує даті початку");
        }
        let rule = DateException {
            from,
            through,
            mode: self.mode,
        };
        if rules
            .iter()
            .enumerate()
            .any(|(index, existing)| Some(index) != self.editing && rule.overlaps(existing))
        {
            return Err("Ці дати вже охоплює інший виняток");
        }
        if let Some(index) = self.editing {
            rules[index] = rule;
        } else {
            rules.push(rule);
        }
        rules.sort_by_key(|period| period.from);
        Ok(())
    }
}

fn parse_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%d.%m.%Y").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_day_is_inclusive_and_overlaps_are_rejected() {
        let today = parse_date("28.11.2026").unwrap();
        let mut editor = CalendarEditor::new(today);
        let mut rules = Vec::new();
        editor.apply(&mut rules).unwrap();
        assert_eq!(rules[0].through, today);
        assert!(editor.apply(&mut rules).is_err());
        editor.editing = Some(0);
        editor.through = "30.11.2026".into();
        editor.apply(&mut rules).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].through, parse_date("30.11.2026").unwrap());
    }
}

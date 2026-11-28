//! Головне вікно застосунку: розклад, звуки, резервні копії, журнал.

use crate::autostart;
use crate::bundle::{self, PreparedBundle};
use crate::calendar::CalendarEditor;
use crate::controls::{Action, Controls};
use crate::model::{self, Bell, Config, DayMode, WEEK};
use crate::scheduler::{Event, Scheduler};
use crate::storage::{append_log, format_size, BackupInfo, SoundInfo, Storage};
use crate::theme::{self, pal, pal_ctx};
use crate::updates::Updates;
use chrono::{DateTime, Datelike, Local, Utc};
use eframe::egui::{self, Color32, RichText};
use tray_icon::{TrayIcon, TrayIconBuilder};
use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Момент старту процесу для діагностики «з останнього update()».
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// Мілісекунди від старту останнього виклику `update()`.
static LAST_UPDATE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Чи `update()` встиг обробити останню подію «показати вікно».
static SHOW_HANDLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Скільки мілісекунд минуло з останнього оновлення `LAST_UPDATE_MS`.
fn ms_since_last_update() -> u64 {
    let start = START.get_or_init(Instant::now);
    let last = LAST_UPDATE_MS.load(std::sync::atomic::Ordering::Relaxed);
    (start.elapsed().as_millis() as u64).saturating_sub(last)
}

/// Дописує рядок у `logs/bells.log` із міткою часу без `self` (потокобезпечно).
pub(crate) fn log_file_line(message: &str) {
    let logs = base_dir().join("logs");
    let _ = std::fs::create_dir_all(&logs);
    append_log(&logs, message);
}

/// Власний тумблер увімкнення дзвінка (≈34×18).
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, tooltip: &str) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(34.0, 18.0), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    if ui.is_rect_visible(rect) {
        let p = pal(ui);
        let painter = ui.painter();
        let track_fill = if *on { p.green } else { p.surface2 };
        painter.rect_filled(rect, 9.0, track_fill);
        if !*on {
            painter.rect_stroke(
                rect,
                9.0,
                egui::Stroke::new(1.0_f32, p.surface1),
                egui::StrokeKind::Inside,
            );
        }
        let knob_x = if *on { rect.right() - 9.0 } else { rect.left() + 9.0 };
        let knob_color = if *on { p.on_accent } else { p.overlay0 };
        painter.circle_filled(egui::pos2(knob_x, rect.center().y), 7.0, knob_color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, "Дзвінок")
    });
    response.on_hover_text(tooltip).changed()
}

/// Однакова кнопка-іконка (▶, ×) з hover-станом.
fn icon_button(
    ui: &mut egui::Ui,
    icon: &str,
    tooltip: &str,
    size: egui::Vec2,
    hover_color: Option<Color32>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = pal(ui);
        let hovered = response.hovered();
        let fill = if hovered { p.surface1 } else { p.surface0 };
        let text_color = if hovered {
            hover_color.unwrap_or(p.text)
        } else {
            p.text
        };
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, fill);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(13.0),
            text_color,
        );
    }
    response.on_hover_text(tooltip)
}

/// Ключ сортування групи пар: час дзвінка з kind == "start", якщо є,
/// інакше мінімальний час у групі (легасі-одиночні).
fn group_sort_key(bells: &[crate::model::Bell], group: &[usize]) -> u32 {
    let idx = group
        .iter()
        .copied()
        .find(|&i| bells[i].kind == "start")
        .or_else(|| {
            group
                .iter()
                .copied()
                .min_by_key(|&i| bells[i].minutes().unwrap_or(u32::MAX))
        });
    idx.and_then(|i| bells[i].minutes()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod sort_tests {
    use super::group_sort_key;
    use crate::model::Bell;

    fn bell(time: &str, kind: &str, pair: Option<String>) -> Bell {
        Bell {
            id: String::new(),
            time: time.into(),
            label: String::new(),
            sound: String::new(),
            days: vec![],
            volume: 80,
            enabled: true,
            kind: kind.into(),
            pair,
        }
    }

    #[test]
    fn pair_2330_after_0830() {
        let bells = vec![
            bell("08:30", "start", Some("p1".into())),
            bell("09:15", "end", Some("p1".into())),
            bell("23:30", "start", Some("p2".into())),
            bell("00:15", "end", Some("p2".into())),
        ];
        let g1 = vec![0usize, 1];
        let g2 = vec![2usize, 3];
        assert!(group_sort_key(&bells, &g1) < group_sort_key(&bells, &g2));
    }
}

fn day_full_name(day: u8) -> &'static str {
    match day {
        0 => "Неділя",
        1 => "Понеділок",
        2 => "Вівторок",
        3 => "Середа",
        4 => "Четвер",
        5 => "П'ятниця",
        6 => "Субота",
        _ => "",
    }
}

struct LogEntry {
    time: String,
    text: String,
    ok: bool,
}

#[derive(Clone)]
enum Confirm {
    Sound(String),
    Backup(String),
    Bell { ids: Vec<String>, short: bool, label: String },
}

pub struct DzvinokApp {
    storage: Arc<Storage>,
    scheduler: Scheduler,
    cfg: Config,
    sounds: Vec<SoundInfo>,
    backups: Vec<BackupInfo>,
    log: Vec<LogEntry>,
    dirty: bool,
    save_at: Option<Instant>,
    status: String,
    status_ok: bool,
    confirm: Option<Confirm>,
    tray_icon: Option<TrayIcon>,
    menu_show: Option<MenuItem>,
    menu_quit: Option<MenuItem>,
    menu_event_rx: std::sync::mpsc::Receiver<tray_icon::menu::MenuId>,
    tray_click_rx: std::sync::mpsc::Receiver<()>,
    quitting: bool,
    active_tab: usize,
    edit_short: bool,
    calendar: CalendarEditor,
    controls: Option<Controls>,
    settings_open: bool,
    startup_in_tray: bool,
    autostart_enabled: Option<bool>,
    autostart_error: Option<String>,
    bundle_preview: Option<PreparedBundle>,
    updates: Updates,
}

impl DzvinokApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_in_tray: bool) -> std::io::Result<Self> {
        install_fonts(&cc.egui_ctx);

        let storage = Arc::new(Storage::new(base_dir()));
        let mut cfg = storage.load();
        theme::apply(&cc.egui_ctx, theme::pref_from(&cfg.settings.theme));
        if !storage.config_path().exists() {
            // Перший запуск: одразу створюємо файл розкладу.
            cfg.sanitize();
            let _ = storage.save(&cfg);
        }
        let _ = storage.backup(&cfg, false);
        let sounds = storage.sounds();
        let backups = storage.backups();
        let scheduler = Scheduler::new(Arc::clone(&storage), cfg.clone())?;
        let updates = Updates::new(&storage.base);

        let (menu_tx, menu_rx) = std::sync::mpsc::channel();
        let (click_tx, click_rx) = std::sync::mpsc::channel();
        let mut app = Self {
            scheduler,
            storage,
            cfg,
            sounds,
            backups,
            log: Vec::new(),
            dirty: false,
            save_at: None,
            status: String::new(),
            status_ok: true,
            confirm: None,
            tray_icon: None,
            menu_show: None,
            menu_quit: None,
            menu_event_rx: menu_rx,
            tray_click_rx: click_rx,
            quitting: false,
            active_tab: 0,
            edit_short: false,
            calendar: CalendarEditor::new(Local::now().date_naive()),
            controls: None,
            settings_open: false,
            startup_in_tray,
            autostart_enabled: None,
            autostart_error: None,
            bundle_preview: None,
            updates,
        };
        app.setup_tray(&cc.egui_ctx, menu_tx, click_tx);
        app.log_push("Застосунок запущено", true);
        Ok(app)
    }

    /* ------------------------------------------------------------- трей */

    fn setup_tray(&mut self, ctx: &egui::Context, menu_tx: std::sync::mpsc::Sender<tray_icon::menu::MenuId>, click_tx: std::sync::mpsc::Sender<()>) {
        let menu = Menu::new();
        let show = MenuItem::new("Показати вікно", true, None);
        let quit = MenuItem::new("Вихід", true, None);
        let menu_show_id = show.id().clone();
        let menu_quit_id = quit.id().clone();
        let _ = menu.append(&show);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);

        const TRAY_ICON_BYTES: &[u8] = include_bytes!("../assets/icon-32.rgba");
        let icon = if TRAY_ICON_BYTES.len() == 32 * 32 * 4 {
            match tray_icon::Icon::from_rgba(TRAY_ICON_BYTES.to_vec(), 32, 32) {
                Ok(i) => Some(i),
                Err(_) => None,
            }
        } else {
            None
        };
        let tray_builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Шкільні дзвінки");
        let tray_builder = if let Some(i) = icon {
            tray_builder.with_icon(i)
        } else {
            self.log_push("Іконка трею: невірний розмір icon-32.rgba, залишено за замовчуванням", false);
            tray_builder
        };
        let tray = tray_builder.build();

        match tray {
            Ok(t) => {
                self.tray_icon = Some(t);
                self.menu_show = Some(show);
                self.menu_quit = Some(quit);
                self.log_push("Трей: створено", true);
            }
            Err(err) => {
                self.log_push(&format!("Трей: помилка {err}"), false);
            }
        }

        // Обробники подій трею на потоці трею: спершу пишуть діагностику в
        // logs/bells.log, потім пересилають id/сигнал у канал і будять цикл
        // оновлення. Якщо update() не встигає за 1500 мс, показ і вихід
        // виконуються напряму з цього потоку.
        let menu_tx = std::sync::Mutex::new(menu_tx);
        let click_tx = std::sync::Mutex::new(click_tx);
        let ctx_menu = ctx.clone();
        tray_icon::menu::MenuEvent::set_event_handler(Some(move |event: tray_icon::menu::MenuEvent| {
            log_file_line(&format!(
                "OK Трей(потік): меню id={}, з останнього update() минуло {} мс",
                event.id.0,
                ms_since_last_update()
            ));
            let is_show = event.id == menu_show_id;
            let is_quit = event.id == menu_quit_id;
            if is_show {
                SHOW_HANDLED.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            if let Ok(guard) = menu_tx.lock() {
                let _ = guard.send(event.id);
            }
            if is_show {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(1500));
                    if !SHOW_HANDLED.load(std::sync::atomic::Ordering::SeqCst) {
                        SHOW_HANDLED.store(true, std::sync::atomic::Ordering::SeqCst);
                        show_window_win32();
                    }
                });
            }
            if is_quit {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(1500));
                    std::process::exit(0);
                });
            }
            ctx_menu.request_repaint();
        }));
        let ctx_click = ctx.clone();
        tray_icon::TrayIconEvent::set_event_handler(Some(move |event: tray_icon::TrayIconEvent| {
            let show_window = matches!(
                event,
                tray_icon::TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                }
            );
            if show_window {
                log_file_line(&format!(
                    "OK Трей(потік): клік лівою, з останнього update() минуло {} мс",
                    ms_since_last_update()
                ));
                SHOW_HANDLED.store(false, std::sync::atomic::Ordering::SeqCst);
                if let Ok(guard) = click_tx.lock() {
                    let _ = guard.send(());
                }
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(1500));
                    if !SHOW_HANDLED.load(std::sync::atomic::Ordering::SeqCst) {
                        SHOW_HANDLED.store(true, std::sync::atomic::Ordering::SeqCst);
                        show_window_win32();
                    }
                });
                ctx_click.request_repaint();
            }
        }));
    }

    fn hide_window(&self, _ctx: &egui::Context) {
        #[cfg(windows)]
        unsafe {
            let title: Vec<u16> = "Шкільні дзвінки\0".encode_utf16().collect();
            // Also try the test title
            let hwnd = windows_find_window(&title);
            if hwnd != 0 {
                // Ховаємо, переміщуючи вікно за межі екрана і зменшуючи його.
                // (SW_HIDE зупиняє цикл оновлення eframe, тому використовуємо цей прийом.)
                const GWL_EXSTYLE: i32 = -20;
                const WS_EX_TOOLWINDOW: u32 = 0x00000080;
                const WS_EX_APPWINDOW: u32 = 0x00040000;
                const SWP_NOZORDER: u32 = 0x0004;
                const SWP_NOACTIVATE: u32 = 0x0010;
                const SWP_FRAMECHANGED: u32 = 0x0020;
                #[link(name = "user32")]
                extern "system" {
                    fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
                    fn SetWindowLongW(hwnd: isize, index: i32, value: i32) -> i32;
                }
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let new_ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
                SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
                windows_set_window_pos(hwnd, -32000, -32000, 1, 1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
        }
    }

    fn show_window(&self, _ctx: &egui::Context) {
        show_window_win32();
    }

    fn mark_dirty(&mut self) {
        self.scheduler.update(&self.cfg);
        self.dirty = true;
        self.status = "Зберігаю…".to_string();
        self.status_ok = true;
        self.save_at = Some(Instant::now() + Duration::from_millis(700));
    }

    fn autosave(&mut self) {
        if !self.dirty {
            return;
        }
        if let Some(at) = self.save_at {
            if Instant::now() < at {
                return;
            }
        }
        self.save_now();
    }

    fn save_now(&mut self) {
        self.cfg.sanitize();
        self.scheduler.update(&self.cfg);
        match self.storage.save(&self.cfg) {
            Ok(()) => {
                let _ = self.storage.backup(&self.cfg, false);
                self.backups = self.storage.backups();
                self.status = format!("Збережено {}", Local::now().format("%H:%M:%S"));
                self.status_ok = true;
                self.dirty = false;
                self.save_at = None;
            }
            Err(err) => {
                self.status = format!("Помилка збереження: {err}");
                self.status_ok = false;
            }
        }
    }

    fn log_push(&mut self, text: &str, ok: bool) {
        self.storage
            .log_file(&format!("{} {text}", if ok { "OK " } else { "ERR" }));
        self.show_log(Event {
            time: Local::now().format("%H:%M:%S").to_string(),
            text: text.to_string(),
            ok,
        });
    }

    fn show_log(&mut self, event: Event) {
        self.log.insert(
            0,
            LogEntry {
                time: event.time,
                text: event.text,
                ok: event.ok,
            },
        );
        self.log.truncate(40);
    }

    fn refresh_sounds(&mut self) {
        self.sounds = self.storage.sounds();
    }

    fn refresh_backups(&mut self) {
        self.backups = self.storage.backups();
    }

    fn editable_bells(&self) -> &[Bell] {
        if self.edit_short {
            &self.cfg.short_bells
        } else {
            &self.cfg.bells
        }
    }

    fn editable_bells_mut(&mut self) -> &mut Vec<Bell> {
        if self.edit_short {
            &mut self.cfg.short_bells
        } else {
            &mut self.cfg.bells
        }
    }

    fn add_pair(&mut self) {
        let start_time = match self.editable_bells().iter().filter_map(|b| b.minutes()).max() {
            Some(m) => {
                let total = (m + 45) % (24 * 60);
                format!("{:02}:{:02}", total / 60, total % 60)
            }
            None => "08:30".to_string(),
        };
        let end_total = model::parse_time(&start_time)
            .map(|(h, m)| (h * 60 + m + 45) % (24 * 60))
            .unwrap_or(9 * 60 + 15);
        let end_time = format!("{:02}:{:02}", end_total / 60, end_total % 60);

        let sound = self
            .sounds
            .first()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let pair = model::new_id();

        self.editable_bells_mut().push(Bell {
            id: model::new_id(),
            time: start_time,
            label: String::new(),
            sound: sound.clone(),
            days: vec![1, 2, 3, 4, 5],
            volume: 85,
            enabled: true,
            kind: "start".into(),
            pair: Some(pair.clone()),
        });
        self.editable_bells_mut().push(Bell {
            id: model::new_id(),
            time: end_time,
            label: String::new(),
            sound,
            days: vec![1, 2, 3, 4, 5],
            volume: 85,
            enabled: true,
            kind: "end".into(),
            pair: Some(pair),
        });
        model::sort_bells(self.editable_bells_mut());
        self.mark_dirty();
    }

    fn play_sound(&mut self, sound: &str, volume: u8, label: &str) {
        self.scheduler.play(sound, volume, label);
    }

    fn set_pause(&mut self, now: DateTime<Local>, until: DateTime<Utc>) {
        self.cfg.set_pause_until(now, until);
        self.mark_dirty();
        self.save_now();
        let message = if until > now {
            format!("Розклад призупинено до {}", until.with_timezone(&Local).format("%d.%m.%Y %H:%M"))
        } else {
            "Паузу завершено".into()
        };
        self.log_push(&message, true);
    }

    fn control_bar(&mut self, ui: &mut egui::Ui, now: DateTime<Local>) {
        let p = pal(ui);
        if ui.button("Подати дзвінок зараз").clicked() {
            let preferred = self.cfg.bells_for_mode(self.cfg.mode_at(now.date_naive()))
                .iter().find(|bell| bell.enabled && !bell.sound.is_empty()).map(|bell| bell.sound.as_str());
            self.controls = Some(Controls::ring(&self.sounds, preferred));
        }
        if ui.button("Зупинити звук").clicked() {
            self.scheduler.stop();
        }
        let paused_until = self.cfg.paused_until(now);
        if ui.button("Пауза до…").clicked() {
            let end = paused_until.unwrap_or_else(|| now + chrono::Duration::minutes(30));
            self.controls = Some(Controls::pause(end));
        }
        if let Some(until) = paused_until {
            ui.label(RichText::new(format!("Пауза до {}", until.format("%d.%m %H:%M"))).color(p.warn_text));
            if ui.button("Завершити паузу").clicked() {
                self.set_pause(now, now.to_utc());
            }
        }
        if !self.status_ok && !self.status.is_empty() {
            ui.label(RichText::new(&self.status).color(p.red));
        }
    }

    fn control_dialog(&mut self, ctx: &egui::Context, now: DateTime<Local>) {
        let action = self.controls.as_mut().and_then(|pane| pane.show(ctx, &self.sounds, now));
        match action {
            Some(Action::Ring(sound, volume)) => self.play_sound(&sound, volume, "Ручний дзвінок"),
            Some(Action::PauseUntil(until)) => self.set_pause(now, until),
            Some(Action::Close) => {}
            None => return,
        }
        self.controls = None;
    }

    /* ---------------------------------------------------------------- панелі */

    fn top_bar(&mut self, ui: &mut egui::Ui, now: &DateTime<Local>) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Шкільні дзвінки").size(18.0).strong());
                ui.label(
                    RichText::new("Розклад, звуки та резервні копії")
                        .size(11.0)
                        .color(p.subtext0),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Налаштування").clicked() {
                    self.settings_open = true;
                    self.autostart_error = None;
                    match autostart::enabled() {
                        Ok(enabled) => self.autostart_enabled = Some(enabled),
                        Err(err) => {
                            self.autostart_enabled = None;
                            self.autostart_error = Some(err.to_string());
                        }
                    }
                }
                let mut enabled = self.cfg.settings.enabled;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if toggle_switch(ui, &mut enabled, "Усі дзвінки за розкладом") {
                        self.cfg.settings.enabled = enabled;
                        self.mark_dirty();
                    }
                    let label = if enabled {
                        "Дзвінки увімкнені"
                    } else {
                        "Дзвінки вимкнені"
                    };
                    let color = if enabled { p.ok_text } else { p.red };
                    ui.label(RichText::new(label).size(12.0).color(color));
                });

                if self.scheduler.active() > 0 {
                    ui.label(RichText::new("♪ грає").size(12.0).color(p.blue));
                }

                ui.add_space(18.0);
                ui.vertical(|ui| {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(now.format("%H:%M:%S").to_string())
                                    .size(26.0)
                                    .strong()
                                    .monospace(),
                            );
                        },
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new(model::date_uk(now)).size(11.0).color(p.subtext0));
                        },
                    );
                });
            });
        });
    }

    fn main_panel(&mut self, ui: &mut egui::Ui, now: &DateTime<Local>) {
        match self.active_tab {
            0 => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Редагування розкладу");
                    ui.selectable_value(&mut self.edit_short, false, DayMode::Regular.label());
                    ui.selectable_value(&mut self.edit_short, true, DayMode::Short.label());
                    if self.edit_short && self.cfg.short_bells.is_empty() && !self.cfg.bells.is_empty()
                        && ui.button("Скопіювати звичайний").clicked()
                    {
                        self.cfg.short_bells = self.cfg.bells.clone();
                        self.mark_dirty();
                    }
                });
                ui.add_space(8.0);
                ui.push_id(self.edit_short, |ui| self.schedule_card(ui));
            }
            1 => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.sounds_card(ui));
            }
            _ => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.calendar.show(ui, &mut self.cfg.exceptions, now.date_naive()) {
                            self.mark_dirty();
                        }
                        if self.cfg.exceptions.iter().any(|rule| rule.mode == DayMode::Short)
                            && !self.cfg.short_bells.iter().any(|bell| bell.enabled && bell.minutes().is_some())
                        {
                            ui.label(RichText::new("У скороченому розкладі немає увімкнених дзвінків.").color(pal(ui).warn_text));
                        }
                        if !self.status.is_empty() {
                            let palette = pal(ui);
                            let color = if self.status_ok { palette.subtext0 } else { palette.red };
                            ui.label(RichText::new(&self.status).color(color));
                        }
                    });
            }
        }
    }

    fn schedule_card(&mut self, ui: &mut egui::Ui) {
        let panel_h = ui.available_height();
        let p = pal(ui);

        egui::Frame::NONE
            .fill(p.base)
            .stroke(egui::Stroke::new(1.0_f32, p.surface0))
            .inner_margin(egui::Margin::same(16))
            .corner_radius(egui::CornerRadius::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                let inner_h = (panel_h - 32.0).max(320.0);

                // Шапка.
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Розклад дзвінків").size(16.0).strong());
                        ui.label(
                            RichText::new("Кожен рядок — пара: початок і кінець уроку")
                                .size(11.5)
                                .color(p.subtext0),
                        );
                    });

                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if !self.status.is_empty() {
                                let color = if !self.status_ok {
                                    p.red
                                } else if self.dirty {
                                    p.subtext0
                                } else {
                                    p.ok_text
                                };
                                ui.label(RichText::new(&self.status).size(11.5).color(color));
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("+ Додати пару").strong().color(p.on_accent),
                                    )
                                    .fill(p.blue),
                                )
                                .clicked()
                            {
                                self.add_pair();
                            }
                        },
                    );
                });

                let header_h = ui.min_rect().height();
                ui.add_space(10.0);

                let show_empty = self.editable_bells().is_empty();
                let show_none = !show_empty && !self.editable_bells().iter().any(|bell| bell.enabled && bell.minutes().is_some());
                let note_h = if show_empty || show_none { 24.0 } else { 0.0 };

                let list_h = (inner_h - header_h - 18.0 - note_h).max(160.0);

                let groups = self.pair_groups();
                let warnings = crate::validation::schedule_warnings(self.editable_bells(), |name| {
                    self.storage.sound_path(name).is_some()
                });

                egui::ScrollArea::vertical()
                    .id_salt("schedule_list")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut changed = false;

                        for g in &groups {
                            // Визначаємо стартовий і кінцевий дзвінок у парі.
                            let mut start_idx: Option<usize> = None;
                            let mut end_idx: Option<usize> = None;
                            for &i in g {
                                match self.editable_bells()[i].kind.as_str() {
                                    "start" => start_idx = Some(i),
                                    "end" => end_idx = Some(i),
                                    _ => {
                                        if start_idx.is_none() {
                                            start_idx = Some(i);
                                        } else if end_idx.is_none() {
                                            end_idx = Some(i);
                                        }
                                    }
                                }
                            }
                            if g.len() == 1 {
                                // Один дзвінок без пари — показуємо лише його час.
                                if start_idx.is_none() && end_idx.is_none() {
                                    // fallback
                                }
                            }
                            // Якщо є лише один індекс у обох — рознесемо.
                            if start_idx == end_idx && g.len() >= 2 {
                                // розподілити за часом
                                let mut sorted = g.clone();
                                sorted.sort_by_key(|&i| self.editable_bells()[i].minutes().unwrap_or(u32::MAX));
                                start_idx = Some(sorted[0]);
                                end_idx = Some(sorted[sorted.len() - 1]);
                            }

                            let rep = start_idx.or(end_idx).unwrap();

                            egui::Frame::NONE
                                .fill(p.mantle)
                                .stroke(egui::Stroke::new(1.0_f32, p.surface0))
                                .inner_margin(egui::Margin::same(10))
                                .corner_radius(egui::CornerRadius::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());

                                    let list_w = ui.available_width();
                                    let (combo_w, slider_w) = if list_w < 620.0 {
                                        (130.0, 100.0)
                                    } else {
                                        (150.0, 140.0)
                                    };

                                    let en_state = self.editable_bells()[rep].enabled;
                                    let muted = !en_state;
                                    let label_color = if muted { p.overlay0 } else { p.subtext0 };
                                    let time_color_start = if muted { p.overlay0 } else { p.ok_text };
                                    let time_color_end = if muted { p.overlay0 } else { p.warn_text };

                                    let is_legacy = g.len() == 1;
                                    let legacy_kind = if is_legacy {
                                        self.editable_bells()[rep].kind.clone()
                                    } else {
                                        String::new()
                                    };

                                    // Рядок 1: часи + назва + дії.
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;

                                        if is_legacy {
                                            // Чіп замість порожньої половини «—».
                                            let (chip_text, chip_fill, chip_text_color) = match legacy_kind.as_str() {
                                                "start" => ("Початок", p.green, Color32::from_rgb(0x11, 0x11, 0x1b)),
                                                "end" => ("Кінець", p.peach, Color32::from_rgb(0x11, 0x11, 0x1b)),
                                                _ => ("Дзвінок", p.surface2, p.text),
                                            };
                                            let chip_resp = egui::Frame::NONE
                                                .fill(chip_fill)
                                                .corner_radius(egui::CornerRadius::same(6))
                                                .inner_margin(egui::Margin::symmetric(6, 2))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(chip_text).size(10.0).strong().color(chip_text_color),
                                                    );
                                                });
                                            chip_resp.response.on_hover_text("Одиночний дзвінок (старий формат)");

                                            let target = rep;
                                            let valid = model::parse_time(&self.editable_bells()[target].time).is_some();
                                            let col = match legacy_kind.as_str() {
                                                "start" => time_color_start,
                                                "end" => time_color_end,
                                                _ => p.text,
                                            };
                                            let edit = egui::TextEdit::singleline(&mut self.editable_bells_mut()[target].time)
                                                .font(egui::TextStyle::Monospace)
                                                .char_limit(5)
                                                .text_color(if valid { col } else { p.red });
                                            if ui.add_sized([50.0, 22.0], edit).changed() {
                                                changed = true;
                                            }
                                        } else {
                                            ui.label(RichText::new("Початок").size(10.5).color(label_color));
                                            if let Some(si) = start_idx {
                                            let valid = model::parse_time(&self.editable_bells()[si].time).is_some();
                                                let edit = egui::TextEdit::singleline(&mut self.editable_bells_mut()[si].time)
                                                    .font(egui::TextStyle::Monospace)
                                                    .char_limit(5)
                                                    .text_color(if valid { time_color_start } else { p.red });
                                                if ui.add_sized([50.0, 22.0], edit).changed() {
                                                    changed = true;
                                                }
                                            }
                                            ui.label(RichText::new("→").size(12.0).color(p.overlay0));
                                            ui.label(RichText::new("Кінець").size(10.5).color(label_color));
                                            if let Some(ei) = end_idx {
                                            let valid = model::parse_time(&self.editable_bells()[ei].time).is_some();
                                                let edit = egui::TextEdit::singleline(&mut self.editable_bells_mut()[ei].time)
                                                    .font(egui::TextStyle::Monospace)
                                                    .char_limit(5)
                                                    .text_color(if valid { time_color_end } else { p.red });
                                                if ui.add_sized([50.0, 22.0], edit).changed() {
                                                    changed = true;
                                                }
                                            }
                                        }

                                        // Назва (спільна) — займає вільний простір.
                                        let label_target = start_idx.or(end_idx).unwrap_or(rep);
                                        let name_w = (ui.available_width() - 130.0).max(80.0);
                                        if ui
                                            .add_sized(
                                                [name_w, 22.0],
                                                egui::TextEdit::singleline(&mut self.editable_bells_mut()[label_target].label)
                                                    .hint_text("Напр. 1 урок"),
                                            )
                                            .changed()
                                        {
                                            let lbl = self.editable_bells()[label_target].label.clone();
                                            for &i in g {
                                                self.editable_bells_mut()[i].label = lbl.clone();
                                            }
                                            changed = true;
                                        }

                                        // Правий кластер: тумблер, ▶, ×.
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let mut en = self.editable_bells()[rep].enabled;
                                        if toggle_switch(ui, &mut en, "Увімкнути/вимкнути дзвінок") {
                                            for &i in g {
                                                self.editable_bells_mut()[i].enabled = en;
                                            }
                                            changed = true;
                                        }
                                        let play_resp = icon_button(ui, "▶", "Прослухати", egui::vec2(30.0, 26.0), None);
                                        if play_resp.clicked() {
                                            let s = self.editable_bells()[rep].sound.clone();
                                            let v = self.editable_bells()[rep].volume;
                                            let l = self.editable_bells()[rep].label.clone();
                                            self.play_sound(&s, v, &l);
                                        }
                                        let del_resp = icon_button(ui, "×", "Видалити пару", egui::vec2(30.0, 26.0), Some(p.red));
                                        if del_resp.clicked() {
                                            let label = if is_legacy {
                                                self.editable_bells()[rep].time.clone()
                                            } else {
                                                let s = start_idx
                                                    .map(|i| self.editable_bells()[i].time.clone())
                                                    .unwrap_or_default();
                                                let e = end_idx
                                                    .map(|i| self.editable_bells()[i].time.clone())
                                                    .unwrap_or_default();
                                                format!("{s} → {e}")
                                            };
                                            self.confirm = Some(Confirm::Bell {
                                                ids: g.iter().map(|&i| self.editable_bells()[i].id.clone()).collect(),
                                                short: self.edit_short,
                                                label,
                                            });
                                        }
                                    });

                                    // Рядок 2: звук + гучність + дні.
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let sounds: Vec<String> = self.sounds.iter().map(|s| s.name.clone()).collect();
                                        let before = self.editable_bells()[rep].sound.clone();
                                        let missing = (!self.editable_bells()[rep].sound.is_empty()
                                            && !sounds.contains(&self.editable_bells()[rep].sound))
                                        .then(|| self.editable_bells()[rep].sound.clone());
                                        let selected = if self.editable_bells()[rep].sound.is_empty() {
                                            "—".to_string()
                                        } else {
                                            self.editable_bells()[rep].sound.clone()
                                        };
                                        egui::ComboBox::from_id_salt(("sound", self.editable_bells()[rep].id.as_str()))
                                            .selected_text(RichText::new(selected).size(11.5))
                                            .width(combo_w)
                                            .show_ui(ui, |ui| {
                                                if sounds.is_empty() {
                                                    ui.label(RichText::new("Немає файлів").size(11.0).color(p.subtext0));
                                                }
                                                for name in &sounds {
                                                    ui.selectable_value(&mut self.editable_bells_mut()[rep].sound, name.clone(), name.as_str());
                                                }
                                                if let Some(name) = missing {
                                                    ui.selectable_value(&mut self.editable_bells_mut()[rep].sound, name.clone(), format!("⚠ {name}"));
                                                }
                                            });
                                        if before != self.editable_bells()[rep].sound {
                                            let s = self.editable_bells()[rep].sound.clone();
                                            for &i in g {
                                                self.editable_bells_mut()[i].sound = s.clone();
                                            }
                                            changed = true;
                                        }

                                        ui.label(RichText::new("Гучність").size(10.5).color(label_color));
                                        ui.spacing_mut().slider_width = slider_w;
                                        let mut vol = self.editable_bells()[rep].volume;
                                        let v = ui.add(
                                            egui::Slider::new(&mut vol, 0..=100)
                                                .show_value(true)
                                                .suffix(" %"),
                                        );
                                        if v.changed() {
                                            self.editable_bells_mut()[rep].volume = vol;
                                            for &i in g {
                                                self.editable_bells_mut()[i].volume = vol;
                                            }
                                            changed = true;
                                        }

                                        // Дні тижня — власні чіпи.
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.spacing_mut().button_padding = egui::vec2(0.0, 0.0);
                                        let rep = rep;
                                        for (day, _label) in WEEK {
                                            let on = self.editable_bells()[rep].days.contains(&day);
                                            let (rect, resp) = ui.allocate_exact_size(
                                                egui::vec2(30.0, 24.0),
                                                egui::Sense::click(),
                                            );
                                            if resp.clicked() {
                                                if on {
                                                    if self.editable_bells()[rep].days.len() > 1 {
                                                        for &i in g {
                                                            self.editable_bells_mut()[i].days.retain(|d| *d != day);
                                                        }
                                                    }
                                                } else {
                                                    for &i in g {
                                                        if !self.editable_bells()[i].days.contains(&day) {
                                                            self.editable_bells_mut()[i].days.push(day);
                                                        }
                                                    }
                                                }
                                                for &i in g {
                                                    self.editable_bells_mut()[i].days.sort_by_key(|d| (*d + 6) % 7);
                                                }
                                                changed = true;
                                            }
                                            if ui.is_rect_visible(rect) {
                                                let p = pal(ui);
                                                let (fill, text_color) = if on {
                                                    (p.blue, p.on_accent)
                                                } else if resp.hovered() {
                                                    (p.surface1, p.subtext0)
                                                } else {
                                                    (p.surface0, p.subtext0)
                                                };
                                                let painter = ui.painter();
                                                painter.rect_filled(rect, 6.0, fill);
                                                let short = match day {
                                                    1 => "Пн",
                                                    2 => "Вт",
                                                    3 => "Ср",
                                                    4 => "Чт",
                                                    5 => "Пт",
                                                    6 => "Сб",
                                                    0 => "Нд",
                                                    _ => "",
                                                };
                                                painter.text(
                                                    rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    short,
                                                    egui::FontId::proportional(10.5),
                                                    text_color,
                                                );
                                            }
                                            resp.on_hover_text(day_full_name(day));
                                        }
                                    });
                                    let messages: std::collections::BTreeSet<_> = g.iter()
                                        .flat_map(|&index| warnings[index].iter()).collect();
                                    if !messages.is_empty() {
                                        ui.horizontal_wrapped(|ui| {
                                            for warning in messages {
                                                ui.label(RichText::new(format!("⚠ {warning}")).size(11.0).color(p.warn_text));
                                            }
                                        });
                                    }
                                });

                            ui.add_space(8.0);
                        }

                        ui.add_space(12.0);

                        if changed {
                            self.mark_dirty();
                        }
                    });

                if show_empty {
                    ui.label(
                        RichText::new("Розклад порожній — натисніть «+ Додати пару».")
                            .size(12.0)
                            .color(p.subtext0),
                    );
                } else if show_none {
                    ui.label(
                        RichText::new(
                            "Жоден дзвінок не увімкнений — зараз нічого не лунатиме.",
                        )
                        .size(11.5)
                        .color(p.yellow),
                    );
                }

                ui.set_min_height(inner_h);
            });
    }

    fn pair_groups(&self) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        // Згруповані пари.
        let mut pair_ids: Vec<String> = Vec::new();
        for b in self.editable_bells() {
            if let Some(p) = &b.pair {
                if !pair_ids.contains(p) {
                    pair_ids.push(p.clone());
                }
            }
        }
        for pid in &pair_ids {
            let idxs: Vec<usize> = (0..self.editable_bells().len())
                .filter(|&i| self.editable_bells()[i].pair.as_deref() == Some(pid.as_str()))
                .collect();
            if !idxs.is_empty() {
                groups.push(idxs);
            }
        }
        // Поодинокі дзвінки без пари.
        for i in 0..self.editable_bells().len() {
            if self.editable_bells()[i].pair.is_none() {
                groups.push(vec![i]);
            }
        }
        // Сортування за найранішим часом у групі.
        groups.sort_by_key(|g| group_sort_key(self.editable_bells(), g));
        groups
    }
    fn sounds_card(&mut self, ui: &mut egui::Ui) {
        let mut play: Option<String> = None;
        let mut delete: Option<String> = None;
        let mut add = false;
        let p = pal(ui);

        egui::Frame::NONE
            .fill(p.base)
            .stroke(egui::Stroke::new(1.0_f32, p.surface0))
            .inner_margin(egui::Margin::same(16))
            .corner_radius(egui::CornerRadius::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Звуки").size(16.0).strong());
                        ui.label(
                            RichText::new(
                                "Файли лежать у папці sounds/ · MP3, WAV, OGG, M4A",
                            )
                            .size(11.5)
                            .color(p.subtext0),
                        );
                    });
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button("↑ Додати файл…").clicked() {
                                add = true;
                            }
                        },
                    );
                });

                ui.add_space(8.0);

                if self.sounds.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("Немає звуків. Додайте файл кнопкою «Додати файл…».")
                                .size(12.0)
                                .color(p.subtext0),
                        );
                        ui.add_space(12.0);
                    });
                }

                for sound in &self.sounds {
                    let used = self.cfg.all_bells().filter(|b| b.sound == sound.name).count();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(&sound.name).size(12.5).strong());
                        ui.label(
                            RichText::new(format_size(sound.size))
                                .size(10.5)
                                .color(p.subtext0),
                        );
                        if used > 0 {
                            ui.label(
                                RichText::new(format!("використовується в {used} дзвінках"))
                                    .size(10.0)
                                    .color(p.subtext0),
                            );
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let del = icon_button(ui, "×", "Видалити файл", egui::vec2(30.0, 26.0), Some(p.red));
                                if del.clicked() {
                                    delete = Some(sound.name.clone());
                                }
                                let play_btn = icon_button(ui, "▶", "Прослухати", egui::vec2(30.0, 26.0), None);
                                if play_btn.clicked() {
                                    play = Some(sound.name.clone());
                                }
                            },
                        );
                    });
                    // тонкий роздільник
                    let rect = ui.available_rect_before_wrap();
                    let y = rect.top();
                    ui.painter().hline(
                        rect.x_range(),
                        y,
                        egui::Stroke::new(1.0_f32, p.surface0),
                    );
                    ui.add_space(4.0);
                }
            });

        if add {
            self.add_sounds_dialog();
        }
        if let Some(name) = play {
            self.play_sound(&name, 85, "перевірка");
        }
        if let Some(name) = delete {
            self.confirm = Some(Confirm::Sound(name));
        }
    }

    fn next_card(&mut self, ui: &mut egui::Ui, now: &DateTime<Local>) {
        let p = pal(ui);
        let soft = p.on_accent.gamma_multiply(0.8);
        egui::Frame::NONE
            .fill(p.blue)
            .inner_margin(egui::Margin::same(16))
            .corner_radius(egui::CornerRadius::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let active_mode = self.cfg.mode_at(now.date_naive());
                ui.label(
                    RichText::new(format!("Сьогодні · {}", active_mode.label()))
                        .size(11.5)
                        .strong()
                        .color(p.on_accent),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("НАСТУПНИЙ ДЗВІНОК")
                        .size(9.5)
                        .strong()
                        .color(soft),
                );
                ui.add_space(4.0);

                match self.cfg.next_bell(*now) {
                    Some((bell, at)) => {
                        ui.label(
                            RichText::new(&bell.time)
                                .size(34.0)
                                .strong()
                                .color(p.on_accent),
                        );
                        let fallback_title = bell.label.trim().is_empty();
                        let title = if fallback_title {
                            match bell.kind.as_str() {
                                "start" => "Початок уроку".to_string(),
                                "end" => "Кінець уроку".to_string(),
                                _ => "Дзвінок".to_string(),
                            }
                        } else {
                            bell.label.clone()
                        };
                        ui.label(RichText::new(title).size(13.0).color(p.on_accent));
                        if !bell.kind.is_empty() && !fallback_title {
                            let (txt, col) = match bell.kind.as_str() {
                                "start" => ("Початок", p.green),
                                "end" => ("Кінець", p.peach),
                                _ => ("", p.on_accent),
                            };
                            if !txt.is_empty() {
                                // Заливка бейджа (green/peach) світла в обох темах,
                                // тому текст має бути темним завжди; on_accent у Latte
                                // світлий і дає поганий контраст (≈2.2:1).
                                let badge_text = Color32::from_rgb(0x11, 0x11, 0x1b);
                                egui::Frame::NONE
                                    .fill(col)
                                    .corner_radius(egui::CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(7, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(txt)
                                                .size(10.5)
                                                .strong()
                                                .color(badge_text),
                                        );
                                    });
                            }
                        }

                        let seconds = (at - *now).num_seconds().max(0);
                        let when = if at.date_naive() == now.date_naive() {
                            "сьогодні".to_string()
                        } else {
                            format!("{} {}", model::WEEKDAYS_FULL[at.weekday().num_days_from_monday() as usize], at.format("%d.%m.%Y"))
                        };
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("{when} · через {}", human_diff(seconds)))
                                .size(11.5)
                                .color(soft),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new("—")
                                .size(34.0)
                                .strong()
                                .color(p.on_accent),
                        );
                        if active_mode == DayMode::Silent && self.cfg.settings.enabled {
                            ui.label(RichText::new("На сьогодні заплановано день без дзвінків.").size(12.0).color(p.on_accent));
                        } else if self.cfg.settings.enabled {
                            ui.label(
                                RichText::new("Немає активних дзвінків")
                                    .size(13.0)
                                    .color(p.on_accent),
                            );
                            ui.label(
                                RichText::new("Додайте дзвінок або увімкніть наявні")
                                    .size(11.5)
                                    .color(soft),
                            );
                        } else {
                            ui.label(
                                RichText::new("Дзвінки вимкнено")
                                    .size(13.0)
                                    .color(p.on_accent),
                            );
                            ui.label(
                                RichText::new("Увімкніть перемикач «Дзвінки» у шапці")
                                    .size(11.5)
                                    .color(soft),
                            );
                        }
                    }
                }
            });
    }

    fn backups_card(&mut self, ui: &mut egui::Ui) {
        let mut create = false;
        let mut export = false;
        let mut import = false;
        let mut export_bundle = false;
        let mut import_bundle = false;
        let mut restore: Option<String> = None;
        let mut delete: Option<String> = None;
        let p = pal(ui);

        egui::Frame::NONE
            .fill(p.base)
            .stroke(egui::Stroke::new(1.0_f32, p.surface0))
            .inner_margin(egui::Margin::same(14))
            .corner_radius(egui::CornerRadius::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Резервні копії").size(15.0).strong());
                ui.label(
                    RichText::new("Автоматично у папці backups/")
                        .size(11.0)
                        .color(p.subtext0),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    if ui.button("Створити копію").clicked() {
                        create = true;
                    }
                    if ui.button("↓ Експорт").clicked() {
                        export = true;
                    }
                    if ui.button("↑ Імпорт").clicked() {
                        import = true;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Зберегти ZIP зі звуками").clicked() {
                        export_bundle = true;
                    }
                    if ui.button("Відкрити ZIP").clicked() {
                        import_bundle = true;
                    }
                });
                ui.add_space(8.0);

                if self.backups.is_empty() {
                    ui.label(
                        RichText::new("Копій ще немає — вони створяться автоматично.")
                            .size(11.0)
                            .color(p.subtext0),
                    );
                }

                egui::ScrollArea::vertical()
                    .id_salt("backups_scroll")
                    .max_height(90.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for backup in &self.backups {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&backup.label).size(12.0).strong());
                                    let subtitle = if backup.label == backup.name {
                                        format_size(backup.size)
                                    } else {
                                        format!("{} · {}", format_size(backup.size), backup.name)
                                    };
                                    ui.label(RichText::new(subtitle).size(10.0).color(p.subtext0));
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("×").on_hover_text("Видалити копію").clicked() {
                                            delete = Some(backup.name.clone());
                                        }
                                        if ui
                                            .small_button("↺")
                                            .on_hover_text("Відновити")
                                            .clicked()
                                        {
                                            restore = Some(backup.name.clone());
                                        }
                                    },
                                );
                            });
                            ui.separator();
                        }
                    });
            });

        if create {
            match self.storage.backup(&self.cfg, true) {
                Ok(_) => {
                    self.refresh_backups();
                    self.log_push("Створено резервну копію", true);
                }
                Err(err) => self.log_push(&format!("Копія: {err}"), false),
            }
        }
        if export {
            self.export_dialog();
        }
        if import {
            self.import_dialog();
        }
        if export_bundle {
            self.export_bundle_dialog();
        }
        if import_bundle {
            self.open_bundle_dialog();
        }
        if let Some(name) = restore {
            match self.storage.restore(&name) {
                Ok(cfg) => {
                    let _ = self.storage.backup(&self.cfg, true);
                    self.cfg = cfg;
                    self.calendar = CalendarEditor::new(Local::now().date_naive());
                    self.confirm = None;
                    self.save_now();
                    self.refresh_backups();
                    self.log_push(&format!("Відновлено копію {name}"), true);
                }
                Err(err) => self.log_push(&format!("Відновлення: {err}"), false),
            }
        }
        if let Some(name) = delete {
            self.confirm = Some(Confirm::Backup(name));
        }
    }

    fn log_card(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        egui::Frame::NONE
            .fill(p.base)
            .stroke(egui::Stroke::new(1.0_f32, p.surface0))
            .inner_margin(egui::Margin::same(14))
            .corner_radius(egui::CornerRadius::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Журнал").size(15.0).strong());
                ui.label(RichText::new("Останні події").size(11.0).color(p.subtext0));
                ui.add_space(8.0);

                if self.log.is_empty() {
                    ui.label(RichText::new("Подій ще не було.").size(11.0).color(p.subtext0));
                }

                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .max_height(110.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for entry in &self.log {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&entry.time)
                                        .size(10.5)
                                        .monospace()
                                        .color(p.subtext0),
                                );
                                ui.label(
                                    RichText::new(&entry.text).size(11.0).color(if entry.ok {
                                        p.text
                                    } else {
                                        p.red
                                    }),
                                );
                            });
                        }
                    });
            });
    }

    /* ------------------------------------------------------------------ дії */

    fn add_sounds_dialog(&mut self) {
        let files = rfd::FileDialog::new()
            .add_filter("Аудіо", &["mp3", "wav", "ogg", "m4a", "aac", "flac"])
            .pick_files();
        let Some(files) = files else {
            return;
        };

        let mut added = 0usize;
        for file in files {
            match self.storage.import_sound(&file) {
                Ok(_) => added += 1,
                Err(err) => self.log_push(
                    &format!("Не вдалось додати {}: {err}", file.display()),
                    false,
                ),
            }
        }

        self.refresh_sounds();
        if added > 0 {
            self.log_push(&format!("Додано звуків: {added}"), true);
            let first = self.sounds.first().map(|s| s.name.clone());
            if let Some(first) = first {
                let mut filled = false;
                for bell in self.cfg.all_bells_mut() {
                    if bell.sound.is_empty() {
                        bell.sound = first.clone();
                        filled = true;
                    }
                }
                if filled {
                    self.mark_dirty();
                }
            }
        }
    }

    fn export_dialog(&mut self) {
        let default_name = format!("schedule-{}.json", Local::now().format("%Y%m%d"));
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("Файл розкладу", &["json"])
            .save_file()
        else {
            return;
        };
        match self.storage.export(&self.cfg, &path) {
            Ok(()) => self.log_push(&format!("Експортовано у {}", path.display()), true),
            Err(err) => self.log_push(&format!("Експорт: {err}"), false),
        }
    }

    fn import_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Файл розкладу", &["json"])
            .pick_file()
        else {
            return;
        };
        match self.storage.import_config(&path) {
            Ok(cfg) => {
                let _ = self.storage.backup(&self.cfg, true);
                self.cfg = cfg;
                self.calendar = CalendarEditor::new(Local::now().date_naive());
                self.confirm = None;
                self.save_now();
                self.refresh_backups();
                self.log_push("Розклад імпортовано", true);
            }
            Err(err) => self.log_push(&format!("Імпорт: {err}"), false),
        }
    }

    fn export_bundle_dialog(&mut self) {
        let default_name = format!("dzvinky-backup-{}.zip", Local::now().format("%Y%m%d"));
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("Пакет зі звуками", &["zip"])
            .save_file()
        else {
            return;
        };
        match bundle::export(&self.storage, &self.cfg, &path) {
            Ok(count) => self.log_push(&format!("Пакет збережено · аудіофайлів: {count}"), true),
            Err(err) => self.log_push(&format!("Помилка експорту ZIP: {err}"), false),
        }
    }

    fn open_bundle_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Пакет зі звуками", &["zip"])
            .pick_file()
        else {
            return;
        };
        match bundle::prepare(&self.storage, &path) {
            Ok(preview) => self.bundle_preview = Some(preview),
            Err(err) => self.log_push(&format!("Помилка перевірки ZIP: {err}"), false),
        }
    }

    fn show_bundle_preview(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.bundle_preview else { return };
        let mut restore = false;
        let mut cancel = false;
        let window = egui::Modal::new(egui::Id::new("bundle-preview")).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading("Відновлення з ZIP");
            ui.label(format!(
                "Звичайних дзвінків: {} · скорочених: {}",
                preview.config.bells.len(), preview.config.short_bells.len(),
            ));
            ui.label(format!(
                "Винятків у календарі: {} · аудіофайлів: {}",
                preview.config.exceptions.len(), preview.sound_count(),
            ));
            if !preview.missing.is_empty() {
                let warning = pal(ui).warn_text;
                ui.label(RichText::new("У пакеті відсутні деякі звуки з розкладу").color(warning));
                for name in preview.missing.iter().take(5) {
                    ui.label(name);
                }
                if preview.missing.len() > 5 {
                    ui.label(format!("Ще файлів: {}", preview.missing.len() - 5));
                }
            }
            ui.separator();
            ui.label("Поточний розклад буде замінено після створення резервної копії.");
            ui.horizontal(|ui| {
                restore = ui.button("Відновити з пакета").clicked();
                cancel = ui.button("Скасувати").clicked();
            });
        });
        if restore {
            let Some(preview) = self.bundle_preview.take() else { return };
            match preview.restore(&self.storage, &self.cfg) {
                Ok(cfg) => {
                    self.cfg = cfg;
                    theme::apply(ctx, theme::pref_from(&self.cfg.settings.theme));
                    self.scheduler.update(&self.cfg);
                    self.calendar = CalendarEditor::new(Local::now().date_naive());
                    self.refresh_sounds();
                    self.status = "Розклад відновлено з пакета".into();
                    self.status_ok = true;
                    self.dirty = false;
                    self.save_at = None;
                    self.log_push("Відновлено розклад і звуки з ZIP", true);
                }
                Err(err) => self.log_push(&format!("Помилка відновлення ZIP: {err}"), false),
            }
            self.refresh_backups();
        } else if cancel || window.should_close() {
            self.bundle_preview = None;
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.confirm.clone() else {
            return;
        };

        let (title, text) = match &kind {
            Confirm::Sound(name) => {
                let used = self.cfg.all_bells().filter(|b| b.sound == *name).count();
                let text = if used > 0 {
                    format!(
                        "Файл «{name}» буде видалено з папки sounds/. Він використовується у {used} дзвінках: після видалення вони спрацьовуватимуть без звуку (у журналі з'явиться помилка «Файл {name} не знайдено у sounds/»)."
                    )
                } else {
                    format!("Файл «{name}» буде видалено з папки sounds/.")
                };
                ("Видалити файл?", text)
            }
            Confirm::Backup(name) => (
                "Видалити копію?",
                format!("Резервну копію «{name}» буде видалено."),
            ),
            Confirm::Bell { ids, short, label } => {
                let title = if ids.len() > 1 {
                    "Видалити пару?"
                } else {
                    "Видалити дзвінок?"
                };
                let profile = if *short { DayMode::Short } else { DayMode::Regular };
                (title, format!("«{label}» буде видалено з розкладу «{}».", profile.label()))
            }
        };

        let mut apply = false;
        let mut close = false;

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let p = pal(ui);
                ui.label(RichText::new(text).size(12.5));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Видалити").color(p.on_accent),
                            )
                            .fill(p.red),
                        )
                        .clicked()
                    {
                        apply = true;
                        close = true;
                    }
                    if ui.button("Скасувати").clicked() {
                        close = true;
                    }
                });
            });

        if apply {
            match kind {
                Confirm::Sound(name) => {
                    let used = self.cfg.all_bells().filter(|b| b.sound == *name).count();
                    match self.storage.delete_sound(&name) {
                        Ok(()) => {
                            self.refresh_sounds();
                            let mut note = format!("Видалено файл {name}");
                            if used > 0 {
                                note.push_str(&format!(" (використовувався у {used} дзвінках)"));
                            }
                            self.log_push(&note, true);
                        }
                        Err(err) => self.log_push(&format!("Видалення файлу: {err}"), false),
                    }
                }
                Confirm::Backup(name) => {
                    if let Err(err) = self.storage.delete_backup(&name) {
                        self.log_push(&format!("Видалення копії: {err}"), false);
                    }
                    self.refresh_backups();
                }
                Confirm::Bell { ids, short, .. } => {
                    let bells = if short { &mut self.cfg.short_bells } else { &mut self.cfg.bells };
                    bells.retain(|bell| !ids.contains(&bell.id));
                    model::sort_bells(bells);
                    self.mark_dirty();
                    self.log_push("Видалено дзвінок із розкладу", true);
                }
            }
        }

        if close {
            self.confirm = None;
        }
    }
}

impl eframe::App for DzvinokApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.startup_in_tray) {
            if self.tray_icon.is_some() {
                self.hide_window(ctx);
            } else {
                self.show_window(ctx);
            }
        }
        let start = START.get_or_init(Instant::now);
        LAST_UPDATE_MS.store(
            start.elapsed().as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        let now = Local::now();
        let p = pal_ctx(ctx);

        // Дренуємо канали подій трею (надходять через set_event_handler на
        // потоці трею), щоб не залежати від перемальовування.
        let mut processed = 0usize;
        while let Ok(()) = self.tray_click_rx.try_recv() {
            processed += 1;
            self.show_window(ctx);
            SHOW_HANDLED.store(true, std::sync::atomic::Ordering::SeqCst);
        }

        let mut exit_requested = false;
        while let Ok(id) = self.menu_event_rx.try_recv() {
            processed += 1;
            let show_id = self.menu_show.as_ref().map(|m| m.id().clone());
            let quit_id = self.menu_quit.as_ref().map(|m| m.id().clone());
            let which = if Some(&id) == show_id.as_ref() {
                "показати"
            } else if Some(&id) == quit_id.as_ref() {
                "вихід"
            } else {
                "жоден"
            };
            self.log_push(&format!("Трей: подія меню id={}, збіг: {}", id.0, which), true);
            if Some(&id) == show_id.as_ref() {
                self.show_window(ctx);
                SHOW_HANDLED.store(true, std::sync::atomic::Ordering::SeqCst);
            } else if Some(&id) == quit_id.as_ref() {
                exit_requested = true;
            }
        }

        if processed > 0 {
            self.log_push(&format!("update: оброблено {processed} подій"), true);
        }

        if exit_requested {
            self.log_push("Вихід: початок", true);
            self.quitting = true;
            if self.dirty {
                self.save_now();
            }
            self.scheduler.shutdown();
            if let Err(error) = self.updates.install_after_exit() {
                self.log_push(&format!("Помилка запуску оновлення: {error}"), false);
            }
            self.tray_icon = None;
            self.log_push("Вихід: завершення", true);
            std::process::exit(0);
        }

        // Перехоплення закриття вікна → ховатися в трей.
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested {
            if self.quitting {
                // дозволяємо закриття
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_window(ctx);
            }
        }

        while let Ok(event) = self.scheduler.events.try_recv() {
            self.show_log(event);
        }
        self.autosave();
        self.updates.tick();

        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::NONE
                    .fill(p.base)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| self.top_bar(ui, &now));

        // Вкладки
        egui::TopBottomPanel::top("tabs")
            .frame(
                egui::Frame::NONE
                    .fill(p.base)
                    .inner_margin(egui::Margin::symmetric(16, 6)),
            )
            .show(ctx, |ui| {
                let p = pal(ui);
                ui.horizontal_wrapped(|ui| {
                    for (i, name) in [(0, "Розклад"), (1, "Звуки"), (2, "Календар")].iter() {
                        let selected = self.active_tab == *i;
                        // `.strong()` інакше бере `strong_text_color` (text) і на синій
                        // заливці виходить нечитабельним — тому колір задаємо явно.
                        let color = if selected { p.on_accent } else { p.text };
                        let text = RichText::new(*name).size(13.0).strong().color(color);
                        if ui.selectable_label(selected, text).clicked() {
                            self.active_tab = *i;
                        }
                    }
                    ui.separator();
                    self.control_bar(ui, now);
                });
            });

        egui::SidePanel::right("side")
            .exact_width(330.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(p.mantle)
                    .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 16,
                bottom: 24,
            }),
            )
            .show(ctx, |ui| {
                self.next_card(ui, &now);
                ui.add_space(12.0);
                egui::ScrollArea::vertical()
                    .id_salt("side_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.backups_card(ui);
                        ui.add_space(12.0);
                        self.log_card(ui);
                    });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.mantle)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 16,
                        bottom: 24,
                    }),
            )
            .show(ctx, |ui| self.main_panel(ui, &now));

        self.confirm_modal(ctx);
        self.control_dialog(ctx, now);
        self.show_bundle_preview(ctx);

        // Вікно налаштувань
        if self.settings_open {
            let p = pal_ctx(ctx);
            let mut close_requested = false;
            let modal_resp = egui::Modal::new(egui::Id::new("settings_modal"))
                .frame(
                    egui::Frame::NONE
                        .fill(p.base)
                        .stroke(egui::Stroke::new(1.0_f32, p.surface1))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(20)),
                )
                .show(ctx, |ui| {
                    ui.set_width(380.0);
                    // Заголовок + кнопка закриття
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Налаштування").size(15.0).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, "×", "Закрити", egui::vec2(26.0, 26.0), Some(p.red)).clicked() {
                                close_requested = true;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Загальні
                    ui.label(RichText::new("Загальні").size(12.0).strong().color(p.subtext0));
                    ui.add_space(4.0);
                    let mut enabled = self.cfg.settings.enabled;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if toggle_switch(ui, &mut enabled, "Усі дзвінки за розкладом") {
                            self.cfg.settings.enabled = enabled;
                            self.mark_dirty();
                        }
                        let label = if enabled {
                            "Дзвінки увімкнені"
                        } else {
                            "Дзвінки вимкнені"
                        };
                        let color = if enabled { p.ok_text } else { p.red };
                        ui.label(RichText::new(label).size(12.0).color(color));
                    });
                    ui.label(RichText::new("Вимкніть на канікулах або вихідних.").size(11.0).color(p.subtext0));
                    if let Some(mut enabled) = self.autostart_enabled {
                        if ui.checkbox(&mut enabled, "Запускати з Windows у треї").changed() {
                            match autostart::set(enabled) {
                                Ok(()) => {
                                    self.autostart_enabled = Some(enabled);
                                    self.autostart_error = None;
                                }
                                Err(err) => self.autostart_error = Some(err.to_string()),
                            }
                        }
                    }
                    if let Some(error) = &self.autostart_error {
                        ui.label(RichText::new(format!("Автозапуск: {error}")).color(p.red));
                    }
                    ui.separator();
                    self.updates.show(ui);
                    ui.add_space(10.0);

                    // Вигляд — сегментований перемикач
                    ui.label(RichText::new("Вигляд").size(12.0).strong().color(p.subtext0));
                    ui.add_space(4.0);
                    let mut theme = self.cfg.settings.theme.clone();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (val, lbl) in [("auto", "Як у системі"), ("light", "Світла"), ("dark", "Темна")] {
                            let active = theme == val;
                            let (fill, text_color) = if active {
                                (p.blue, p.on_accent)
                            } else {
                                (p.surface0, p.subtext0)
                            };
                            let resp = ui.add_sized(
                                [110.0, 24.0],
                                egui::Button::new(RichText::new(lbl).size(11.5).color(text_color)).fill(fill),
                            );
                            if resp.clicked() && !active {
                                theme = val.to_string();
                            }
                        }
                    });
                    if theme != self.cfg.settings.theme {
                        self.cfg.settings.theme = theme;
                        theme::apply(ctx, theme::pref_from(&self.cfg.settings.theme));
                        self.mark_dirty();
                    }
                    ui.add_space(10.0);

                    // Дані
                    ui.label(RichText::new("Дані").size(12.0).strong().color(p.subtext0));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Звуків: {} · Копій: {}", self.sounds.len(), self.backups.len()))
                            .size(11.5)
                            .color(p.subtext0),
                    );
                });
            if close_requested || modal_resp.backdrop_response.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.settings_open = false;
            }
        }

        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

/* ------------------------------------------------------------------ дрібниці */

fn base_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("DZVINKY_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(project_data_dir))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn project_data_dir(exe_dir: &Path) -> PathBuf {
    let project = match exe_dir.parent() {
        Some(target) if exe_dir.ends_with("release") && target.ends_with("target") => {
            target.parent().unwrap_or(exe_dir)
        }
        _ => exe_dir,
    };
    if !project.join("Cargo.toml").is_file() || !project.join("start.bat").is_file() {
        return exe_dir.to_path_buf();
    }

    let release = project.join("target").join("release");
    if !project.join("data").join("schedule.json").exists()
        && release.join("data").join("schedule.json").is_file()
    {
        return release;
    }
    project.to_path_buf()
}

#[test]
fn both_release_locations_use_the_same_existing_schedule() {
    let project = std::env::temp_dir().join(model::new_id());
    let release = project.join("target").join("release");
    let root_schedule = project.join("data").join("schedule.json");
    let release_schedule = release.join("data").join("schedule.json");
    std::fs::create_dir_all(release_schedule.parent().unwrap()).unwrap();
    std::fs::create_dir_all(root_schedule.parent().unwrap()).unwrap();
    for marker in ["Cargo.toml", "start.bat"] {
        std::fs::write(project.join(marker), "").unwrap();
    }
    std::fs::write(&release_schedule, "{}").unwrap();
    assert_eq!(project_data_dir(&project), release);
    assert_eq!(project_data_dir(&release), release);

    std::fs::write(&root_schedule, "{}").unwrap();
    assert_eq!(project_data_dir(&project), project);
    assert_eq!(project_data_dir(&release), project);
    std::fs::remove_dir_all(project).unwrap();
}

fn human_diff(seconds: i64) -> String {
    let total = seconds.max(0);
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours >= 24 {
        format!("{} дн. {} год", hours / 24, hours % 24)
    } else if hours > 0 {
        format!("{hours} год {minutes:02} хв")
    } else if minutes > 0 {
        format!("{minutes} хв {secs:02} с")
    } else {
        format!("{secs} с")
    }
}

fn install_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "C:/Windows/Fonts/tahoma.ttf",
    ];

    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "ui".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "ui".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("ui".to_owned());
        ctx.set_fonts(fonts);
        return;
    }
}

/// Win32-частина показу вікна без `ctx`: можна викликати з потоку обробника трею.
#[cfg(windows)]
fn show_window_win32() {
    unsafe {
        let title: Vec<u16> = "Шкільні дзвінки\0".encode_utf16().collect();
        let hwnd = windows_find_window(&title);
        if hwnd != 0 {
            const GWL_EXSTYLE: i32 = -20;
            const WS_EX_TOOLWINDOW: u32 = 0x00000080;
            const WS_EX_APPWINDOW: u32 = 0x00040000;
            const SWP_NOZORDER: u32 = 0x0004;
            const SWP_FRAMECHANGED: u32 = 0x0020;
            #[link(name = "user32")]
            extern "system" {
                fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
                fn SetWindowLongW(hwnd: isize, index: i32, value: i32) -> i32;
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let new_ex = (ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW;
            SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
            windows_show_window(hwnd, 9); // SW_RESTORE
            windows_set_window_pos(hwnd, 100, 100, 1240, 740, SWP_NOZORDER | SWP_FRAMECHANGED);
            windows_set_foreground(hwnd);
        }
    }
}

#[cfg(windows)]
unsafe fn windows_find_window(title: &[u16]) -> isize {
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    }
    FindWindowW(std::ptr::null(), title.as_ptr())
}

#[cfg(windows)]
unsafe fn windows_show_window(hwnd: isize, cmd: i32) {
    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    }
    ShowWindow(hwnd, cmd);
}

#[cfg(windows)]
unsafe fn windows_set_foreground(hwnd: isize) {
    #[link(name = "user32")]
    extern "system" {
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    }
    ShowWindow(hwnd, 9);
    SetForegroundWindow(hwnd);
}

#[cfg(windows)]
unsafe fn windows_set_window_pos(hwnd: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(hwnd: isize, hwndafter: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    SetWindowPos(hwnd, 0, x, y, w, h, flags);
}


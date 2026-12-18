use crate::{daemon_client, i18n};
use gtk::{glib, prelude::*};
use omen_types::BatteryTelemetry;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const DAYS: u64 = 30;
const DAY: u64 = 86_400;
type Samples = BTreeMap<u64, f64>;

fn valid(value: f64) -> bool {
    (0.0..=100.0).contains(&value)
}

// Keep the first reading of each UTC day across restarts.
fn record(mut samples: Samples, today: u64, health: f64) -> Samples {
    samples.retain(|&day, value| day <= today && today - day < DAYS && valid(*value));
    if valid(health) {
        samples.entry(today).or_insert(health);
    }
    samples
}

fn load_and_record(dir: &Path, name: &str, today: u64, health: f64) -> Samples {
    let path = dir.join("battery-health.json");
    let old = fs::read(&path)
        .ok()
        .and_then(|s| serde_json::from_slice::<(String, Samples)>(&s).ok())
        .filter(|(stored, _)| stored == name)
        .map(|(_, samples)| samples)
        .unwrap_or_default();
    let samples = record(old, today, health);
    if let Ok(bytes) = serde_json::to_vec(&(name, &samples)) {
        if let Err(err) = fs::create_dir_all(dir)
            .map_err(|e| e.to_string())
            .and_then(|_| glib::file_set_contents(&path, &bytes).map_err(|e| e.to_string()))
        {
            eprintln!("[omen-gui] Cannot save battery history: {err}");
        }
    }
    samples
}

pub(super) struct Chart {
    pub(super) widget: gtk::Box,
    area: gtk::DrawingArea,
    last: Option<(String, u64)>,
}

impl Chart {
    pub(super) fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let title = gtk::Label::new(Some(i18n::t("battery_health_history")));
        title.set_xalign(0.0);
        title.add_css_class("caption");
        widget.append(&title);
        let area = gtk::DrawingArea::builder()
            .content_height(98)
            .hexpand(true)
            .build();
        widget.append(&area);
        widget.set_visible(false);
        Self {
            widget,
            area,
            last: None,
        }
    }

    pub(super) fn update(&mut self, battery: Option<&BatteryTelemetry>) {
        let Some((bat, health)) =
            battery.and_then(|bat| bat.health_pct.filter(|h| valid(*h)).map(|h| (bat, h)))
        else {
            self.widget.set_visible(false);
            return;
        };
        let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        let today = elapsed.as_secs() / DAY;
        self.widget.set_visible(true);
        if self
            .last
            .as_ref()
            .is_some_and(|(name, day)| *day == today && name == &bat.name)
        {
            return;
        }
        self.last = Some((bat.name.clone(), today));
        let name = bat.name.clone();
        let area = self.area.clone();
        glib::spawn_future_local(async move {
            let result = daemon_client::get_runtime()
                .spawn_blocking(move || {
                    load_and_record(
                        &glib::user_data_dir().join("omen-space"),
                        &name,
                        today,
                        health,
                    )
                })
                .await;
            let Ok(samples) = result else { return };
            let tooltip = samples
                .iter()
                .map(|(&day, h)| format!("{} UTC   {h:.1}%", date(day)))
                .collect::<Vec<_>>()
                .join("\n");
            area.set_tooltip_text(Some(&tooltip));
            area.set_draw_func(move |widget, cr, w, h| {
                draw(widget, cr, w, h, &samples, today);
            });
            area.queue_draw();
        });
    }
}

fn date(day: u64) -> String {
    glib::DateTime::from_unix_utc((day * DAY) as i64)
        .and_then(|d| d.format("%Y-%m-%d"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn draw(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    w: i32,
    h: i32,
    samples: &Samples,
    today: u64,
) {
    if w < 185 || h < 50 {
        return;
    }
    let start = today.saturating_sub(DAYS - 1);
    let low = (samples.values().copied().fold(100.0, f64::min) / 10.0)
        .floor()
        .min(9.0)
        * 10.0;
    let x = |day: u64| 40.0 + (day - start) as f64 * (w as f64 - 46.0) / (DAYS - 1) as f64;
    let y = |value: f64| 9.0 + (100.0 - value) * (h as f64 - 33.0) / (100.0 - low);
    let fg = widget.color();
    cr.set_font_size(10.0);
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.8);
    for level in [low, 100.0] {
        cr.move_to(0.0, y(level) + 3.0);
        let _ = cr.show_text(&format!("{level:.0}%"));
        cr.set_line_width(0.5);
        cr.move_to(x(start), y(level));
        cr.line_to(x(today), y(level));
        let _ = cr.stroke();
    }
    for (left, day) in [(x(start), start), (x(today) - 60.0, today)] {
        cr.move_to(left, h as f64 - 4.0);
        let _ = cr.show_text(&date(day));
    }
    cr.set_source_rgb(0.10, 0.65, 0.52);
    cr.set_line_width(2.0);
    let mut previous = None;
    for (&day, &health) in samples {
        if let Some((last, value)) = previous {
            if last + 1 == day {
                cr.move_to(x(last), y(value));
                cr.line_to(x(day), y(health));
                let _ = cr.stroke();
            }
        }
        cr.arc(x(day), y(health), 2.6, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        previous = Some((day, health));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_survives_restart_and_resets_for_a_different_battery() {
        let dir = std::env::temp_dir().join(format!(
            "omen-history-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("battery-health.json"), "incomplete").unwrap();
        assert_eq!(
            load_and_record(&dir, "BAT0", 99, 91.0),
            Samples::from([(99, 91.0)])
        );
        assert_eq!(
            load_and_record(&dir, "BAT0", 100, 90.0),
            Samples::from([(99, 91.0), (100, 90.0)])
        );
        assert_eq!(
            load_and_record(&dir, "BAT1", 101, 99.0),
            Samples::from([(101, 99.0)])
        );
        fs::remove_file(dir.join("battery-health.json")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn first_daily_reading_wins_and_gaps_stay_empty() {
        let data = record(Samples::new(), 100, 91.2);
        let data = record(data, 100, 91.8);
        let data = record(data, 103, 90.0);
        assert_eq!(data, Samples::from([(100, 91.2), (103, 90.0)]));
    }

    #[test]
    fn retain_thirty_days_without_invalid_or_future_readings() {
        let data = Samples::from([(70, 80.0), (71, 81.0), (72, 101.0), (73, -1.0), (101, 90.0)]);
        assert_eq!(record(data, 100, f64::NAN), Samples::from([(71, 81.0)]));
    }
}

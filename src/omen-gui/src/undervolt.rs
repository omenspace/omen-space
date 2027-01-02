use crate::i18n;
use adw::prelude::*;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

/* ─────────────────────────────────────────────────────────────
undervolt.rs — Intel 13th Gen Undervolt & Power Limits
───────────────────────────────────────────────────────────── */

fn is_cpu_locked(cpu: &str) -> bool {
    let name_part = cpu.split('·').next().unwrap_or(cpu).to_uppercase();
    if name_part.contains("AMD") {
        return false;
    } // AMD handled by ryzenadj in daemon
    if !name_part.contains("INTEL") {
        return false;
    }

    // Check for 12, 13, 14th gen
    if name_part.contains("-12")
        || name_part.contains("-13")
        || name_part.contains("-14")
        || name_part.contains(" 12")
        || name_part.contains(" 13")
        || name_part.contains(" 14")
    {
        if name_part.contains("HK") || name_part.contains("HX") {
            return false;
        }
        if name_part.contains("H") || name_part.contains("P") || name_part.contains("U") {
            return true;
        }
    }
    // Check for Core Ultra
    name_part.contains("ULTRA")
}

fn format_power_sub(key: &'static str, min_w: f64, max_w: f64, observed_w: Option<f64>) -> String {
    let base = i18n::t(key)
        .replace("{min}", &(min_w.round() as i32).to_string())
        .replace("{max}", &(max_w.round() as i32).to_string());
    match observed_w {
        Some(obs) => {
            let obs_txt =
                i18n::t("pl_observed_suffix").replace("{}", &(obs.round() as i32).to_string());
            format!("{} ({})", base, obs_txt)
        }
        None => base,
    }
}

fn format_core_offset_label(val: i32, is_amd: bool) -> String {
    if is_amd {
        if val > 0 {
            format!("+{} CO", val)
        } else {
            format!("{} CO", val)
        }
    } else {
        format!("{} mV", val)
    }
}

fn save_battery_settings(enabled: bool, stop: f64, start: f64, off_hold: bool) {
    if let Ok(home) = std::env::var("HOME") {
        let dir = format!("{}/.config/omenspace", home);
        let _ = std::fs::create_dir_all(&dir);
        let path = format!("{}/settings.json", dir);
        let mut json = serde_json::json!({});
        if let Ok(js) = std::fs::read_to_string(&path) {
            if let Ok(j) = serde_json::from_str::<serde_json::Value>(&js) {
                json = j;
            }
        }
        json["battery_care"] = serde_json::json!(enabled);
        json["battery_stop"] = serde_json::json!(stop);
        json["battery_start"] = serde_json::json!(start);
        json["battery_off_hold"] = serde_json::json!(off_hold);
        let _ = std::fs::write(
            path,
            serde_json::to_string_pretty(&json).unwrap_or_default(),
        );
    }
}

fn bat_row_icon(icon_name: &str) -> gtk::Image {
    gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(18)
        .css_classes(["os-settings-row-icon"])
        .valign(gtk::Align::Center)
        .build()
}

#[derive(Clone, Debug)]
struct BatteryLimitViewState {
    supported: bool,
    enabled: bool,
    bypass: bool,
    native_only: bool,
    off_hold_supported: bool,
    limiter_state: String,
    stop: u32,
    start: u32,
    cap: Option<u8>,
    ac_online: bool,
}

impl BatteryLimitViewState {
    fn shows_band(&self) -> bool {
        self.supported && self.enabled && !self.bypass && !self.native_only
    }
}

fn format_battery_limit_description(st: &BatteryLimitViewState) -> String {
    let start_s = st.start.to_string();
    let stop_s = st.stop.to_string();
    if !st.supported {
        return i18n::t("battery_limit_desc_unsupported").to_string();
    }
    if !st.enabled {
        return i18n::t("battery_limit_desc_off").to_string();
    }
    if st.bypass {
        return i18n::t("battery_limit_desc_bypass")
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s);
    }
    if !st.ac_online {
        return i18n::t("battery_limit_desc_battery")
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s);
    }
    if st.native_only {
        return i18n::t("battery_limit_desc_native").replace("{stop}", &stop_s);
    }
    if st.limiter_state == "charging" {
        return match st.cap {
            Some(c) if u32::from(c) > st.start && u32::from(c) < st.stop => {
                i18n::t("battery_limit_desc_deadband_charge")
                    .replace("{cap}", &c.to_string())
                    .replace("{start}", &start_s)
                    .replace("{stop}", &stop_s)
            }
            Some(c) if u32::from(c) <= st.start => i18n::t("battery_limit_desc_below_charge")
                .replace("{cap}", &c.to_string())
                .replace("{start}", &start_s)
                .replace("{stop}", &stop_s),
            _ => i18n::t("battery_limit_desc_charging_range")
                .replace("{start}", &start_s)
                .replace("{stop}", &stop_s),
        };
    }
    match st.cap {
        Some(c) if u32::from(c) >= st.stop => i18n::t("battery_limit_desc_at_stop")
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s),
        Some(c) if u32::from(c) >= st.start => i18n::t("battery_limit_desc_deadband_limit")
            .replace("{cap}", &c.to_string())
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s),
        Some(c) => i18n::t("battery_limit_desc_paused_below")
            .replace("{cap}", &c.to_string())
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s),
        None => i18n::t("battery_limit_desc_paused_range")
            .replace("{start}", &start_s)
            .replace("{stop}", &stop_s),
    }
}

fn format_battery_source_text(
    ac_online: bool,
    charge_limit_pct: Option<u32>,
    st: &BatteryLimitViewState,
) -> String {
    let src_base = if ac_online {
        i18n::t("mon_ac_adapter")
    } else {
        i18n::t("mon_on_battery")
    };
    if !st.shows_band() {
        if let Some(lim) = charge_limit_pct {
            return format!("{} ({}: {}%)", src_base, i18n::t("mon_charge_limit"), lim);
        }
    }
    src_base.to_string()
}

fn rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let rad = r.min(w / 2.0).min(h / 2.0);
    let q = std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -q, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, q);
    cr.arc(x + rad, y + h - rad, rad, q, 2.0 * q);
    cr.arc(x + rad, y + rad, rad, 2.0 * q, 3.0 * q);
    cr.close_path();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BulletLabelKind {
    Start,
    Stop,
    Combined,
    Edge,
}

#[derive(Clone, Debug, PartialEq)]
struct PlacedBulletLabel {
    kind: BulletLabelKind,
    text: String,
    left: f64,
    right: f64,
}

fn layout_bullet_labels(
    start_pct: u32,
    stop_pct: u32,
    track_w: f64,
    measure: impl Fn(&str) -> f64,
) -> Vec<PlacedBulletLabel> {
    let pct_to_x = |p: f64| (p.clamp(0.0, 100.0) / 100.0) * track_w;
    let x_start = pct_to_x(start_pct as f64);
    let x_stop = pct_to_x(stop_pct as f64);
    let place = |text: &str, cx: f64| -> (f64, f64) {
        let tw = measure(text).max(0.0);
        let lx = (cx - tw / 2.0).clamp(0.0, (track_w - tw).max(0.0));
        (lx, lx + tw)
    };
    let mut out: Vec<PlacedBulletLabel> = Vec::with_capacity(4);
    let pad = 4.0;
    let mut try_push = |kind: BulletLabelKind, text: String, cx: f64| {
        let (left, right) = place(&text, cx);
        let collides = out
            .iter()
            .any(|p| !(right + pad <= p.left || left >= p.right + pad));
        if !collides {
            out.push(PlacedBulletLabel {
                kind,
                text,
                left,
                right,
            });
        }
    };

    let start_txt = format!("{start_pct}%");
    let stop_txt = format!("{stop_pct}%");
    let (_, start_r) = place(&start_txt, x_start);
    let (stop_l, _) = place(&stop_txt, x_stop);
    if start_r + pad > stop_l {
        try_push(
            BulletLabelKind::Combined,
            format!("{start_pct}–{stop_pct}%"),
            (x_start + x_stop) / 2.0,
        );
    } else {
        try_push(BulletLabelKind::Stop, stop_txt, x_stop);
        try_push(BulletLabelKind::Start, start_txt, x_start);
    }
    try_push(BulletLabelKind::Edge, "0%".to_string(), 0.0);
    try_push(BulletLabelKind::Edge, "100%".to_string(), track_w);
    out
}

fn render_battery_bullet_bar(
    cr: &gtk::cairo::Context,
    w: i32,
    h: i32,
    st: &BatteryLimitViewState,
    dark: bool,
    fg: (f64, f64, f64),
    bg: (f64, f64, f64),
) {
    if w < 120 || h < 16 {
        return;
    }
    let cap = st.cap;
    let start_pct = st.start;
    let stop_pct = st.stop;
    let show_band = st.shows_band();
    let track_w = w as f64;
    let track_y = if show_band { 6.0 } else { 5.0 };
    let track_h = 10.0;
    let track_r = 5.0;
    let pct_to_x = |p: f64| (p.clamp(0.0, 100.0) / 100.0) * track_w;

    // 1. Track background (exact full width [0, w] so fill and ticks share one origin).
    rounded_rect(cr, 0.0, track_y, track_w, track_h, track_r);
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.10);
    }
    let _ = cr.fill();

    let x_start = pct_to_x(start_pct as f64);
    let x_stop = pct_to_x(stop_pct as f64);
    let band_w = (x_stop - x_start).max(2.0);
    let band_y = track_y - 2.0;
    let band_h = track_h + 4.0;

    // 2. Deadband tint strictly underneath the charge fill so the bar stays pure green.
    if show_band {
        rounded_rect(cr, x_start, band_y, band_w, band_h, 2.0);
        if dark {
            cr.set_source_rgba(0.68, 0.58, 0.98, 0.30);
        } else {
            cr.set_source_rgba(0.41, 0.32, 0.65, 0.20);
        }
        let _ = cr.fill();
    }

    // 3. Charge fill clipped to the rounded track.
    if let Some(c) = cap {
        let fill_w = pct_to_x(c as f64);
        if fill_w > 0.5 {
            let _ = cr.save();
            rounded_rect(cr, 0.0, track_y, track_w, track_h, track_r);
            cr.clip();
            if c < 20 {
                cr.set_source_rgba(0.94, 0.27, 0.27, 1.0);
            } else if dark {
                cr.set_source_rgba(0.18, 0.78, 0.44, 1.0);
            } else {
                cr.set_source_rgba(0.10, 0.64, 0.33, 1.0);
            }
            cr.rectangle(0.0, track_y, fill_w, track_h);
            let _ = cr.fill();
            let _ = cr.restore();
        }
    }

    if !show_band {
        return;
    }

    // 4. Thin dashed deadband outline on top (does not tint the fill).
    cr.set_dash(&[3.0, 2.0], 0.0);
    cr.set_line_width(1.0);
    if dark {
        cr.set_source_rgba(0.76, 0.68, 1.0, 0.85);
    } else {
        cr.set_source_rgba(0.34, 0.25, 0.59, 0.65);
    }
    cr.rectangle(x_start, band_y, band_w, band_h);
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);

    // 5. Cased vertical ticks: draw both casings first so tight gaps (1%) keep both cores crisp.
    cr.set_line_width(4.0);
    cr.set_source_rgba(bg.0, bg.1, bg.2, 0.96);
    for tx in [x_start, x_stop] {
        cr.move_to(tx, track_y - 4.0);
        cr.line_to(tx, track_y + track_h + 4.0);
        let _ = cr.stroke();
    }

    cr.set_line_width(2.0);
    if dark {
        cr.set_source_rgba(0.98, 0.75, 0.14, 0.98);
    } else {
        cr.set_source_rgba(0.85, 0.47, 0.02, 0.98);
    }
    cr.move_to(x_start, track_y - 4.0);
    cr.line_to(x_start, track_y + track_h + 4.0);
    let _ = cr.stroke();

    if dark {
        cr.set_source_rgba(0.77, 0.71, 0.99, 0.98);
    } else {
        cr.set_source_rgba(0.36, 0.13, 0.71, 0.98);
    }
    cr.move_to(x_stop, track_y - 4.0);
    cr.line_to(x_stop, track_y + track_h + 4.0);
    let _ = cr.stroke();

    if h < 30 {
        return;
    }

    // 6. Scale labels directly below the shared track with bbox collision culling.
    let label_y = 32.0;
    cr.set_font_size(10.5);
    let edge_alpha = if dark { 0.65 } else { 0.62 };
    let start_col = if dark {
        (0.99, 0.90, 0.54)
    } else {
        (0.57, 0.25, 0.05)
    };
    let stop_col = if dark {
        (0.87, 0.84, 1.00)
    } else {
        (0.30, 0.11, 0.58)
    };
    let labels = layout_bullet_labels(start_pct, stop_pct, track_w, |text| {
        cr.text_extents(text)
            .map(|e| e.width().max(e.x_advance()))
            .unwrap_or(0.0)
    });
    for lbl in labels {
        let (col, alpha) = match lbl.kind {
            BulletLabelKind::Start => (start_col, 0.98),
            BulletLabelKind::Stop | BulletLabelKind::Combined => (stop_col, 0.98),
            BulletLabelKind::Edge => (fg, edge_alpha),
        };
        cr.set_source_rgba(col.0, col.1, col.2, alpha);
        cr.move_to(lbl.left, label_y);
        let _ = cr.show_text(&lbl.text);
    }
}

fn draw_battery_bullet_bar(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    w: i32,
    h: i32,
    st: &BatteryLimitViewState,
) {
    let fg_rgba = widget.color();
    let fg = (
        fg_rgba.red() as f64,
        fg_rgba.green() as f64,
        fg_rgba.blue() as f64,
    );
    let dark = (0.299 * fg.0 + 0.587 * fg.1 + 0.114 * fg.2) > 0.5;
    let bg = if dark {
        (0.188, 0.180, 0.200)
    } else {
        (0.949, 0.933, 0.953)
    };
    render_battery_bullet_bar(cr, w, h, st, dark, fg, bg);
}

pub fn build_battery_page() -> gtk::Box {
    let mut init_battery_care = false;
    let mut init_battery_stop = 80.0_f64;
    let mut init_battery_start = 75.0_f64;
    let mut init_battery_off_hold = true;

    if let Ok(home) = std::env::var("HOME") {
        let path = format!("{}/.config/omenspace/settings.json", home);
        if let Ok(json_str) = std::fs::read_to_string(&path) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&json_str) {
                if let Some(bc) = json.get("battery_care").and_then(|v| v.as_bool()) {
                    init_battery_care = bc;
                }
                if let Some(bs) = json.get("battery_stop").and_then(|v| v.as_f64()) {
                    init_battery_stop = bs.clamp(50.0, 95.0);
                }
                if let Some(br) = json.get("battery_start").and_then(|v| v.as_f64()) {
                    init_battery_start = br.clamp(20.0, (init_battery_stop - 1.0).max(20.0));
                }
                if let Some(bh) = json.get("battery_off_hold").and_then(|v| v.as_bool()) {
                    init_battery_off_hold = bh;
                }
            }
        }
    }

    let specs = crate::daemon_client::get_hardware_specs_sync();

    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .build();

    // ── Header ───────────────────────────────────────────────
    let hdr = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .margin_bottom(4)
        .build();
    hdr.append(
        &gtk::Label::builder()
            .label(i18n::t("title_undervolt"))
            .css_classes(["page-title"])
            .halign(gtk::Align::Start)
            .build(),
    );
    hdr.append(
        &gtk::Label::builder()
            .label(i18n::t("uv_desc"))
            .css_classes(["os-section-desc"])
            .halign(gtk::Align::Start)
            .build(),
    );
    page.append(&hdr);

    // ── Live Battery Status & 30-Day Health Card ──────────────
    let bat_panel = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .css_classes(["os-panel"])
        .visible(!specs.battery_spec.is_empty())
        .build();

    let bat_head = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    bat_head.append(
        &gtk::Image::builder()
            .icon_name("os-battery-symbolic")
            .pixel_size(20)
            .css_classes(["accent"])
            .valign(gtk::Align::Center)
            .build(),
    );
    bat_head.append(
        &gtk::Label::builder()
            .label(i18n::t("mon_label_battery"))
            .css_classes(["os-panel-title"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build(),
    );
    let bat_status_pill = gtk::Label::builder()
        .label("──")
        .css_classes(["badge-neutral"])
        .valign(gtk::Align::Center)
        .build();
    bat_head.append(&bat_status_pill);
    let bat_wh_lbl = gtk::Label::builder()
        .label("")
        .css_classes(["os-panel-sub"])
        .valign(gtk::Align::Center)
        .build();
    bat_head.append(&bat_wh_lbl);
    let bat_charge_lbl = gtk::Label::builder()
        .label("──%")
        .css_classes(["os-dock-temp"])
        .valign(gtk::Align::Center)
        .margin_start(6)
        .build();
    bat_head.append(&bat_charge_lbl);
    bat_panel.append(&bat_head);

    let bat_view_state = Rc::new(RefCell::new(BatteryLimitViewState {
        supported: true,
        enabled: init_battery_care,
        bypass: false,
        native_only: false,
        off_hold_supported: true,
        limiter_state: if init_battery_care {
            "limiting".to_string()
        } else {
            "disabled".to_string()
        },
        stop: (init_battery_stop.round() as u32).clamp(50, 95),
        start: (init_battery_start.round() as u32).clamp(20, 94),
        cap: None,
        ac_online: true,
    }));

    let bat_bullet_area = gtk::DrawingArea::builder()
        .content_height(if init_battery_care { 38 } else { 20 })
        .hexpand(true)
        .build();
    {
        let st_ref = bat_view_state.clone();
        bat_bullet_area.set_draw_func(move |widget, cr, w, h| {
            let st = st_ref.borrow();
            draw_battery_bullet_bar(widget, cr, w, h, &st);
        });
    }
    bat_panel.append(&bat_bullet_area);

    let make_bat_stat = |label: &str| -> (gtk::Box, gtk::Label) {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .build();
        col.append(
            &gtk::Label::builder()
                .label(label)
                .css_classes(["os-dock-key"])
                .halign(gtk::Align::Start)
                .build(),
        );
        let val = gtk::Label::builder()
            .label("──")
            .css_classes(["os-dock-val-sm"])
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        col.append(&val);
        (col, val)
    };

    let bat_stats_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .homogeneous(true)
        .margin_top(4)
        .build();
    let (s_health, bat_health_val) = make_bat_stat(i18n::t("battery_health"));
    let (s_cycles, bat_cycles_val) = make_bat_stat(i18n::t("bat_cycles"));
    let (s_power, bat_power_val) = make_bat_stat(i18n::t("bat_power"));
    let (s_time, bat_time_val) = make_bat_stat(i18n::t("bat_time_row"));
    bat_stats_row.append(&s_health);
    bat_stats_row.append(&s_cycles);
    bat_stats_row.append(&s_power);
    bat_stats_row.append(&s_time);
    bat_panel.append(&bat_stats_row);

    let bat_src_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    bat_src_row.append(
        &gtk::Label::builder()
            .label(i18n::t("mon_power_source"))
            .css_classes(["os-dock-key"])
            .halign(gtk::Align::Start)
            .hexpand(true)
            .build(),
    );
    let bat_src_val = gtk::Label::builder()
        .label("──")
        .css_classes(["os-dock-val-sm"])
        .halign(gtk::Align::End)
        .build();
    bat_src_row.append(&bat_src_val);
    bat_panel.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    bat_panel.append(&bat_src_row);

    let mut history = crate::monitoring::battery_history::Chart::new();
    bat_panel.append(&history.widget);
    page.append(&bat_panel);

    // ── Battery Charge Limiter (Top) ─────────────────────────
    let bat_status_badge = gtk::Label::builder()
        .label(if init_battery_care {
            i18n::t("battery_limit_status_limiting")
        } else {
            i18n::t("battery_limit_status_off")
        })
        .css_classes([if init_battery_care {
            "badge-ok"
        } else {
            "badge-neutral"
        }])
        .valign(gtk::Align::Center)
        .build();

    let bat_src_limit_pct: Rc<std::cell::Cell<Option<u32>>> = Rc::new(std::cell::Cell::new(None));
    let bat_group = adw::PreferencesGroup::builder()
        .title(i18n::t("battery_limit_group"))
        .header_suffix(&bat_status_badge)
        .build();
    bat_group.set_description(Some(&format_battery_limit_description(
        &bat_view_state.borrow(),
    )));

    let refresh_bat_feedback = {
        let st_ref = bat_view_state.clone();
        let grp = bat_group.clone();
        let badge = bat_status_badge.clone();
        let bullet_area = bat_bullet_area.clone();
        let src_lbl = bat_src_val.clone();
        let src_lim = bat_src_limit_pct.clone();
        Rc::new(move || {
            let st = st_ref.borrow();
            if !st.supported {
                badge.set_label(i18n::t("battery_limit_status_unsupported"));
                badge.set_css_classes(&["badge-warn"]);
            } else if !st.enabled {
                badge.set_label(i18n::t("battery_limit_status_off"));
                badge.set_css_classes(&["badge-neutral"]);
            } else if st.bypass {
                badge.set_label(i18n::t("battery_limit_status_bypassed"));
                badge.set_css_classes(&["badge-accent"]);
            } else if st.limiter_state == "charging" {
                badge.set_label(i18n::t("battery_limit_status_charging"));
                badge.set_css_classes(&["badge-accent"]);
            } else {
                badge.set_label(i18n::t("battery_limit_status_limiting"));
                badge.set_css_classes(&["badge-ok"]);
            }

            let desc = format_battery_limit_description(&st);
            grp.set_description(Some(&desc));
            bullet_area.set_tooltip_text(Some(&desc));

            let want_h = if st.shows_band() { 38 } else { 20 };
            if bullet_area.content_height() != want_h {
                bullet_area.set_content_height(want_h);
            }
            bullet_area.queue_draw();

            src_lbl.set_label(&format_battery_source_text(
                st.ac_online,
                src_lim.get(),
                &st,
            ));
        })
    };
    refresh_bat_feedback();

    {
        let st_ref = bat_view_state.clone();
        let src_lim = bat_src_limit_pct.clone();
        let refresh = refresh_bat_feedback.clone();
        crate::daemon_client::subscribe_telemetry(move |stats| {
            history.update(stats.battery.as_ref());
            if let Some(ref bat) = stats.battery {
                bat_panel.set_visible(true);
                bat_charge_lbl.set_label(&format!("{}%", bat.charge_pct));

                bat_status_pill
                    .set_label(crate::monitoring::format_battery_status_short(bat.status));
                let badge_cls = match bat.status {
                    omen_types::BatteryStatus::Charging | omen_types::BatteryStatus::Full => {
                        "badge-ok"
                    }
                    omen_types::BatteryStatus::Discharging if bat.charge_pct < 20 => "badge-err",
                    omen_types::BatteryStatus::Discharging => "badge-warn",
                    _ => "badge-neutral",
                };
                bat_status_pill.set_css_classes(&[badge_cls]);

                match (bat.energy_now_wh, bat.energy_full_wh) {
                    (Some(now), Some(full)) => {
                        bat_wh_lbl.set_label(&format!("{:.1} / {:.1} Wh", now, full));
                    }
                    _ => bat_wh_lbl.set_label(""),
                }

                if let Some(h) = bat.health_pct {
                    let cap = match (bat.energy_full_wh, bat.energy_design_wh) {
                        (Some(f), Some(d)) => format!(" ({:.1} / {:.1} Wh)", f, d),
                        _ => String::new(),
                    };
                    bat_health_val.set_label(&format!("{:.1}%{}", h, cap));
                } else {
                    bat_health_val.set_label("──");
                }

                if let Some(cycles) = bat.cycle_count {
                    bat_cycles_val.set_label(&cycles.to_string());
                } else {
                    bat_cycles_val.set_label("──");
                }

                let pwr_str = if bat.power_w > 0.0 {
                    format!("{:.1} W", bat.power_w)
                } else {
                    "0.0 W".to_string()
                };
                let volt_str = bat
                    .voltage_v
                    .map(|v| format!(" · {:.2} V", v))
                    .unwrap_or_default();
                bat_power_val.set_label(&format!("{}{}", pwr_str, volt_str));
                bat_time_val.set_label(
                    crate::monitoring::format_battery_time(bat)
                        .as_deref()
                        .unwrap_or("──"),
                );

                {
                    let mut st = st_ref.borrow_mut();
                    st.cap = Some(bat.charge_pct);
                    st.ac_online = bat.ac_online;
                }
                src_lim.set(bat.charge_limit_pct.map(|v| v as u32));
                refresh();
            } else {
                bat_panel.set_visible(false);
            }
        });
    }

    let battery_row = adw::SwitchRow::builder()
        .title(i18n::t("battery_care"))
        .subtitle(i18n::t("battery_care_sub"))
        .build();
    battery_row.add_prefix(&bat_row_icon("os-battery-symbolic"));
    battery_row.set_active(init_battery_care);
    bat_group.add(&battery_row);

    let stop_row = adw::ActionRow::builder()
        .title(i18n::t("battery_limit_stop"))
        .subtitle(i18n::t("battery_limit_stop_sub"))
        .build();
    stop_row.add_prefix(&bat_row_icon("os-shield-symbolic"));
    let stop_spin = gtk::SpinButton::with_range(50.0, 95.0, 5.0);
    stop_spin.set_value(init_battery_stop);
    stop_spin.set_valign(gtk::Align::Center);
    let stop_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    stop_box.append(&stop_spin);
    stop_box.append(
        &gtk::Label::builder()
            .label("%")
            .css_classes(["dim-label"])
            .build(),
    );
    stop_row.add_suffix(&stop_box);
    stop_row.set_sensitive(init_battery_care);
    bat_group.add(&stop_row);

    let start_row = adw::ActionRow::builder()
        .title(i18n::t("battery_limit_start"))
        .subtitle(i18n::t("battery_limit_start_sub"))
        .build();
    start_row.add_prefix(&bat_row_icon("os-zap-symbolic"));
    let init_max_start = (init_battery_stop - 1.0).max(20.0);
    let start_spin = gtk::SpinButton::with_range(20.0, init_max_start, 5.0);
    start_spin.set_value(init_battery_start.clamp(20.0, init_max_start));
    start_spin.set_valign(gtk::Align::Center);
    let start_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    start_box.append(&start_spin);
    start_box.append(
        &gtk::Label::builder()
            .label("%")
            .css_classes(["dim-label"])
            .build(),
    );
    start_row.add_suffix(&start_box);
    start_row.set_sensitive(init_battery_care);
    bat_group.add(&start_row);

    let off_hold_row = adw::SwitchRow::builder()
        .title(i18n::t("battery_limit_off_hold"))
        .subtitle(i18n::t("battery_limit_off_hold_sub"))
        .build();
    off_hold_row.add_prefix(&bat_row_icon("os-lock-symbolic"));
    off_hold_row.set_active(init_battery_off_hold);
    off_hold_row.set_sensitive(init_battery_care);
    bat_group.add(&off_hold_row);
    // Tracked from daemon GetBatteryLimitState so UI updates never re-enable unsupported rows.
    let bat_supported = Rc::new(std::cell::Cell::new(true));
    let native_only = Rc::new(std::cell::Cell::new(false));
    let off_hold_supported = Rc::new(std::cell::Cell::new(true));

    let bypass_row = adw::SwitchRow::builder()
        .title(i18n::t("battery_limit_bypass"))
        .subtitle(i18n::t("battery_limit_bypass_sub"))
        .build();
    bypass_row.add_prefix(&bat_row_icon("os-play-symbolic"));
    bypass_row.set_active(false);
    bypass_row.set_sensitive(init_battery_care);
    bat_group.add(&bypass_row);

    page.append(&bat_group);

    let syncing_battery = Rc::new(std::cell::Cell::new(false));
    let bat_debounce_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let bat_write_in_flight = Rc::new(std::cell::Cell::new(0u32));
    let bat_state_gen = Rc::new(std::cell::Cell::new(0u64));

    struct InFlightGuard(Rc<std::cell::Cell<u32>>);
    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            self.0.set(self.0.get().saturating_sub(1));
        }
    }

    let update_bat_ui = {
        let stop_r = stop_row.clone();
        let start_r = start_row.clone();
        let hold_r = off_hold_row.clone();
        let sup_flag = bat_supported.clone();
        let native_flag = native_only.clone();
        let hold_ok = off_hold_supported.clone();
        let byp_r = bypass_row.clone();
        let bat_sw = battery_row.clone();
        let stop_sp = stop_spin.clone();
        let start_sp = start_spin.clone();
        let st_ref = bat_view_state.clone();
        let refresh = refresh_bat_feedback.clone();
        Rc::new(move || {
            let supported = sup_flag.get();
            let active = supported && bat_sw.is_active();
            let is_native = native_flag.get();
            let hold_sup = hold_ok.get();
            let byp = byp_r.is_active();
            bat_sw.set_sensitive(supported);
            stop_r.set_sensitive(active);
            start_r.set_sensitive(active && !is_native);
            start_r.set_subtitle(if is_native {
                i18n::t("battery_limit_start_sub_native")
            } else {
                i18n::t("battery_limit_start_sub")
            });
            hold_r.set_subtitle(if hold_sup {
                i18n::t("battery_limit_off_hold_sub")
            } else {
                i18n::t("battery_limit_off_hold_unsupported")
            });
            hold_r.set_sensitive(active && !is_native && hold_sup);
            byp_r.set_sensitive(active);
            {
                let mut st = st_ref.borrow_mut();
                st.supported = supported;
                st.enabled = active;
                st.bypass = byp;
                st.native_only = is_native;
                st.off_hold_supported = hold_sup;
                st.stop = (stop_sp.value().round() as u32).clamp(50, 95);
                st.start =
                    (start_sp.value().round() as u32).clamp(20, st.stop.saturating_sub(1).max(20));
            }
            refresh();
        })
    };

    let apply_bat_state = {
        let guard = syncing_battery.clone();
        let bat_sw = battery_row.clone();
        let stop_sp = stop_spin.clone();
        let start_sp = start_spin.clone();
        let hold_sw = off_hold_row.clone();
        let byp_sw = bypass_row.clone();
        let stop_r = stop_row.clone();
        let start_r = start_row.clone();
        let hold_r = off_hold_row.clone();
        let sup_flag = bat_supported.clone();
        let native_flag = native_only.clone();
        let hold_ok = off_hold_supported.clone();
        let byp_r = bypass_row.clone();
        let st_ref = bat_view_state.clone();
        let refresh = refresh_bat_feedback.clone();
        Rc::new(move |val: &serde_json::Value| {
            let supported = val
                .get("supported")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let enabled = val
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let stop = val
                .get("stop")
                .and_then(|v| v.as_f64())
                .unwrap_or(80.0)
                .clamp(50.0, 95.0);
            let max_start = (stop - 1.0).max(20.0);
            let start = val
                .get("start")
                .and_then(|v| v.as_f64())
                .unwrap_or(75.0)
                .clamp(20.0, max_start);
            let off_hold = val
                .get("off_hold")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let bypass = val.get("bypass").and_then(|v| v.as_bool()).unwrap_or(false);
            let off_hold_sup = val
                .get("off_hold_supported")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let lim_state = val
                .get("limiter_state")
                .and_then(|v| v.as_str())
                .unwrap_or("off");
            let backend = val
                .get("backend")
                .and_then(|v| v.as_str())
                .unwrap_or("none");

            guard.set(true);
            bat_sw.set_active(enabled);
            stop_sp.set_value(stop);
            start_sp.set_range(20.0, max_start);
            start_sp.set_value(start);
            hold_sw.set_active(off_hold);
            byp_sw.set_active(bypass);
            guard.set(false);

            save_battery_settings(enabled, stop, start, off_hold);

            let is_native = backend == "native_threshold";
            sup_flag.set(supported);
            native_flag.set(is_native);
            hold_ok.set(off_hold_sup);

            bat_sw.set_sensitive(supported);
            stop_r.set_sensitive(supported && enabled);
            start_r.set_sensitive(supported && enabled && !is_native);
            start_r.set_subtitle(if is_native {
                i18n::t("battery_limit_start_sub_native")
            } else {
                i18n::t("battery_limit_start_sub")
            });
            hold_r.set_subtitle(if off_hold_sup {
                i18n::t("battery_limit_off_hold_sub")
            } else {
                i18n::t("battery_limit_off_hold_unsupported")
            });
            hold_r.set_sensitive(supported && enabled && !is_native && off_hold_sup);
            byp_r.set_sensitive(supported && enabled);

            {
                let mut st = st_ref.borrow_mut();
                st.supported = supported;
                st.enabled = enabled;
                st.bypass = bypass;
                st.native_only = is_native;
                st.off_hold_supported = off_hold_sup;
                st.limiter_state = lim_state.to_string();
                st.stop = stop.round() as u32;
                st.start = start.round() as u32;
            }
            refresh();
        })
    };

    let send_bat_cfg = {
        let bat_sw = battery_row.clone();
        let stop_sp = stop_spin.clone();
        let start_sp = start_spin.clone();
        let hold_sw = off_hold_row.clone();
        let ui = update_bat_ui.clone();
        let guard = syncing_battery.clone();
        let apply_state = apply_bat_state.clone();
        let in_flight_outer = bat_write_in_flight.clone();
        let gen_outer = bat_state_gen.clone();
        Rc::new(move || {
            if guard.get() {
                return;
            }
            let stop_v = (stop_sp.value().round() as u32).clamp(50, 95);
            let max_start = stop_v.saturating_sub(1).max(20);
            let start_v = (start_sp.value().round() as u32).clamp(20, max_start);
            guard.set(true);
            start_sp.set_range(20.0, max_start as f64);
            if start_sp.value().round() as u32 != start_v {
                start_sp.set_value(start_v as f64);
            }
            guard.set(false);
            let enabled = bat_sw.is_active();
            let off_hold = hold_sw.is_active();
            save_battery_settings(enabled, stop_v as f64, start_v as f64, off_hold);
            ui();
            let apply_after = apply_state.clone();
            let in_flight = in_flight_outer.clone();
            let gen_ref = gen_outer.clone();
            let my_gen = gen_ref.get().wrapping_add(1);
            gen_ref.set(my_gen);
            in_flight.set(in_flight.get().saturating_add(1));
            glib::spawn_future_local(async move {
                let _guard = InFlightGuard(in_flight);
                if crate::daemon_client::set_battery_limit_config_async(
                    enabled, stop_v, start_v, off_hold,
                )
                .await
                .is_ok()
                {
                    if let Ok(state_json) =
                        crate::daemon_client::get_battery_limit_state_async().await
                    {
                        if gen_ref.get() == my_gen {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&state_json)
                            {
                                apply_after(&val);
                            }
                        }
                    }
                }
            });
        })
    };

    let schedule_bat_cfg = {
        let timer = bat_debounce_timer.clone();
        let send = send_bat_cfg.clone();
        Rc::new(move || {
            if let Some(id) = timer.borrow_mut().take() {
                id.remove();
            }
            let timer_done = timer.clone();
            let send_done = send.clone();
            let id =
                glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                    *timer_done.borrow_mut() = None;
                    send_done();
                });
            *timer.borrow_mut() = Some(id);
        })
    };

    {
        let f = send_bat_cfg.clone();
        let timer = bat_debounce_timer.clone();
        battery_row.connect_active_notify(move |_| {
            if let Some(id) = timer.borrow_mut().take() {
                id.remove();
            }
            f();
        });
    }
    {
        let sched = schedule_bat_cfg.clone();
        let guard = syncing_battery.clone();
        let start_sp = start_spin.clone();
        stop_spin.connect_value_changed(move |sp| {
            if guard.get() {
                return;
            }
            let stop_v = (sp.value().round() as u32).clamp(50, 95);
            let max_s = (stop_v.saturating_sub(1).max(20)) as f64;
            guard.set(true);
            start_sp.set_range(20.0, max_s);
            if start_sp.value() > max_s {
                start_sp.set_value(max_s);
            }
            guard.set(false);
            sched();
        });
    }
    {
        let sched = schedule_bat_cfg.clone();
        let guard = syncing_battery.clone();
        let stop_sp = stop_spin.clone();
        start_spin.connect_value_changed(move |sp| {
            if guard.get() {
                return;
            }
            let max_s = ((stop_sp.value().round() as u32).clamp(50, 95))
                .saturating_sub(1)
                .max(20) as f64;
            if sp.value() > max_s {
                guard.set(true);
                sp.set_value(max_s);
                guard.set(false);
            }
            sched();
        });
    }
    {
        let f = send_bat_cfg.clone();
        let timer = bat_debounce_timer.clone();
        off_hold_row.connect_active_notify(move |_| {
            if let Some(id) = timer.borrow_mut().take() {
                id.remove();
            }
            f();
        });
    }
    {
        let guard = syncing_battery.clone();
        let ui = update_bat_ui.clone();
        let apply_after = apply_bat_state.clone();
        let in_flight_outer = bat_write_in_flight.clone();
        let gen_outer = bat_state_gen.clone();
        bypass_row.connect_active_notify(move |r| {
            if guard.get() {
                return;
            }
            ui();
            let active = r.is_active();
            let apply_done = apply_after.clone();
            let in_flight = in_flight_outer.clone();
            let gen_ref = gen_outer.clone();
            let my_gen = gen_ref.get().wrapping_add(1);
            gen_ref.set(my_gen);
            in_flight.set(in_flight.get().saturating_add(1));
            glib::spawn_future_local(async move {
                let _guard = InFlightGuard(in_flight);
                if crate::daemon_client::set_battery_bypass_async(active)
                    .await
                    .is_ok()
                {
                    if let Ok(state_json) =
                        crate::daemon_client::get_battery_limit_state_async().await
                    {
                        if gen_ref.get() == my_gen {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&state_json)
                            {
                                apply_done(&val);
                            }
                        }
                    }
                }
            });
        });
    }
    {
        let apply_init = apply_bat_state.clone();
        glib::spawn_future_local(async move {
            if let Ok(state_json) = crate::daemon_client::get_battery_limit_state_async().await {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&state_json) {
                    apply_init(&val);
                }
            }
        });

        let weak_group = bat_group.downgrade();
        let timer_ref = bat_debounce_timer.clone();
        let in_flight_ref = bat_write_in_flight.clone();
        let gen_ref = bat_state_gen.clone();
        let apply_poll = apply_bat_state.clone();
        glib::timeout_add_local(std::time::Duration::from_secs(10), move || {
            if weak_group.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            if timer_ref.borrow().is_some() || in_flight_ref.get() > 0 {
                return glib::ControlFlow::Continue;
            }
            let apply_done = apply_poll.clone();
            let timer_inner = timer_ref.clone();
            let in_flight_inner = in_flight_ref.clone();
            let gen_inner = gen_ref.clone();
            let poll_gen = gen_ref.get();
            glib::spawn_future_local(async move {
                if let Ok(state_json) = crate::daemon_client::get_battery_limit_state_async().await
                {
                    if timer_inner.borrow().is_none()
                        && in_flight_inner.get() == 0
                        && gen_inner.get() == poll_gen
                    {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&state_json) {
                            apply_done(&val);
                        }
                    }
                }
            });
            glib::ControlFlow::Continue
        });
    }

    page
}

/// CPU undervolt offsets, TCC offset, and RAPL power limits (embedded under Performance).
pub fn build_tuning_page() -> gtk::Box {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .build();

    // ── Protection / Warning Banner ───────────────────────────
    let warn_card = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["os-card"])
        .build();

    let warn_icon = gtk::Image::builder()
        .icon_name("os-warning-symbolic")
        .pixel_size(24)
        .valign(gtk::Align::Center)
        .build();
    warn_card.append(&warn_icon);

    let warn_text_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    let warn_title = gtk::Label::builder()
        .label(i18n::t("uv_lock_title"))
        .css_classes(["chip-title"])
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .wrap(true)
        .build();
    warn_text_box.append(&warn_title);

    let warn_desc = gtk::Label::builder()
        .label(i18n::t("uv_lock_desc"))
        .css_classes(["os-section-desc"])
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .wrap(true)
        .build();
    warn_text_box.append(&warn_desc);

    warn_card.append(&warn_text_box);

    let status_badge = gtk::Label::builder()
        .label(i18n::t("msr_protected"))
        .css_classes(["badge-warn"])
        .valign(gtk::Align::Center)
        .build();
    warn_card.append(&status_badge);

    page.append(&warn_card);

    // ── Voltage Offsets Section ───────────────────────────────
    let volt_group = adw::PreferencesGroup::builder()
        .title(i18n::t("voltage_offsets_group"))
        .description(i18n::t("voltage_offsets_desc"))
        .build();

    // 1. Core Voltage Offset — initialize then load from daemon
    let core_val = Rc::new(RefCell::new(0i32));
    let is_amd_state = Rc::new(std::cell::Cell::new(false));
    let core_row = adw::ActionRow::builder()
        .title(i18n::t("core_offset_title"))
        .subtitle(i18n::t("core_offset_sub"))
        .build();
    let core_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, -150.0, 0.0, 5.0);
    core_scale.set_value(0.0);
    core_scale.set_hexpand(true);
    core_scale.set_size_request(200, -1);
    core_scale.set_valign(gtk::Align::Center);
    let core_lbl = gtk::Label::builder()
        .label("0 mV")
        .css_classes(["os-monitor-val-sm"])
        .valign(gtk::Align::Center)
        .margin_start(8)
        .build();
    let core_lbl_clone = core_lbl.clone();
    let core_val_clone = core_val.clone();
    let is_amd_for_core = is_amd_state.clone();
    core_scale.connect_value_changed(move |s| {
        let val = s.value().round() as i32;
        *core_val_clone.borrow_mut() = val;
        core_lbl_clone.set_label(&format_core_offset_label(val, is_amd_for_core.get()));
    });
    core_row.add_suffix(&core_scale);
    core_row.add_suffix(&core_lbl);
    volt_group.add(&core_row);

    // 2. CPU Cache (Ring) Offset
    let cache_row = adw::ActionRow::builder()
        .title(i18n::t("cache_offset_title"))
        .subtitle(i18n::t("cache_offset_sub"))
        .build();
    let cache_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, -150.0, 0.0, 5.0);
    cache_scale.set_value(0.0);
    cache_scale.set_hexpand(true);
    cache_scale.set_size_request(200, -1);
    cache_scale.set_valign(gtk::Align::Center);
    let cache_lbl = gtk::Label::builder()
        .label("0 mV")
        .css_classes(["os-monitor-val-sm"])
        .valign(gtk::Align::Center)
        .margin_start(8)
        .build();
    let cache_lbl_clone = cache_lbl.clone();
    cache_scale.connect_value_changed(move |s| {
        let val = s.value().round() as i32;
        cache_lbl_clone.set_label(&format!("{} mV", val));
    });
    cache_row.add_suffix(&cache_scale);
    cache_row.add_suffix(&cache_lbl);
    volt_group.add(&cache_row);

    page.append(&volt_group);

    // ── Power Limits (PL1 / PL2 / Tau / TCC) ───────────────────
    let pwr_group = adw::PreferencesGroup::builder()
        .title(i18n::t("power_limits_title"))
        .description(i18n::t("power_limits_desc"))
        .build();

    let syncing_pl = Rc::new(std::cell::Cell::new(false));

    // PL1 (Sürekli Güç Limiti)
    let pl1_row = adw::ActionRow::builder()
        .title(i18n::t("pl1_label"))
        .subtitle(format_power_sub("pl1_sub", 15.0, 95.0, None))
        .build();
    let pl1_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 15.0, 95.0, 1.0);
    pl1_scale.set_value(45.0);
    pl1_scale.set_hexpand(true);
    pl1_scale.set_size_request(200, -1);
    pl1_scale.set_valign(gtk::Align::Center);
    let pl1_lbl = gtk::Label::builder()
        .label("45 W")
        .css_classes(["os-monitor-val-sm"])
        .valign(gtk::Align::Center)
        .margin_start(8)
        .build();
    pl1_row.add_suffix(&pl1_scale);
    pl1_row.add_suffix(&pl1_lbl);
    pwr_group.add(&pl1_row);

    // PL2 (Kısa Süreli Turbo Güç Limiti)
    let pl2_row = adw::ActionRow::builder()
        .title(i18n::t("pl2_label"))
        .subtitle(format_power_sub("pl2_sub", 25.0, 130.0, None))
        .build();
    let pl2_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 25.0, 130.0, 1.0);
    pl2_scale.set_value(95.0);
    pl2_scale.set_hexpand(true);
    pl2_scale.set_size_request(200, -1);
    pl2_scale.set_valign(gtk::Align::Center);
    let pl2_lbl = gtk::Label::builder()
        .label("95 W")
        .css_classes(["os-monitor-val-sm"])
        .valign(gtk::Align::Center)
        .margin_start(8)
        .build();
    pl2_row.add_suffix(&pl2_scale);
    pl2_row.add_suffix(&pl2_lbl);
    pwr_group.add(&pl2_row);

    {
        let pl1_lbl_clone = pl1_lbl.clone();
        let pl2_s_for_pl1 = pl2_scale.clone();
        let syncing_pl_1 = syncing_pl.clone();
        pl1_scale.connect_value_changed(move |s| {
            let val = s.value().round() as i32;
            pl1_lbl_clone.set_label(&format!("{} W", val));
            if syncing_pl_1.get() {
                return;
            }
            if pl2_s_for_pl1.value() < val as f64 {
                syncing_pl_1.set(true);
                pl2_s_for_pl1.set_value(val as f64);
                syncing_pl_1.set(false);
            }
        });
    }
    {
        let pl2_lbl_clone = pl2_lbl.clone();
        let pl1_s_for_pl2 = pl1_scale.clone();
        let syncing_pl_2 = syncing_pl.clone();
        pl2_scale.connect_value_changed(move |s| {
            let val = s.value().round() as i32;
            pl2_lbl_clone.set_label(&format!("{} W", val));
            if syncing_pl_2.get() {
                return;
            }
            if pl1_s_for_pl2.value() > val as f64 {
                syncing_pl_2.set(true);
                pl1_s_for_pl2.set_value(val as f64);
                syncing_pl_2.set(false);
            }
        });
    }

    // TCC Offset (Termal Tetikleme Sıcaklığı)
    let tj_max_state = Rc::new(RefCell::new(100i32));
    let is_voltage_locked = Rc::new(RefCell::new(false));
    let is_bios_managed = Rc::new(std::cell::Cell::new(false));
    let is_tcc_locked = Rc::new(RefCell::new(false));
    let loaded_core_mv = Rc::new(RefCell::new(0i32));
    let loaded_cache_mv = Rc::new(RefCell::new(0i32));
    let loaded_tcc = Rc::new(RefCell::new(0i32));

    let tcc_row = adw::ActionRow::builder()
        .title(i18n::t("tcc_label"))
        .subtitle(i18n::t("tcc_sub"))
        .build();
    let tcc_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 15.0, 1.0);
    tcc_scale.set_value(0.0);
    tcc_scale.set_hexpand(true);
    tcc_scale.set_size_request(200, -1);
    tcc_scale.set_valign(gtk::Align::Center);
    let tcc_lbl = gtk::Label::builder()
        .label(format!("100°C ({}: 0°C)", i18n::t("tcc_offset_str")))
        .css_classes(["os-monitor-val-sm"])
        .valign(gtk::Align::Center)
        .margin_start(8)
        .build();
    let tcc_lbl_clone = tcc_lbl.clone();
    let tj_max_for_scale = tj_max_state.clone();
    let tcc_locked_for_scale = is_tcc_locked.clone();
    tcc_scale.connect_value_changed(move |s| {
        let val = s.value().round() as i32;
        let max_temp = *tj_max_for_scale.borrow() - val;
        if *tcc_locked_for_scale.borrow() {
            tcc_lbl_clone.set_label(&format!(
                "{}°C ({}: {}°C · Locked)",
                max_temp,
                i18n::t("tcc_offset_str"),
                val
            ));
        } else {
            tcc_lbl_clone.set_label(&format!(
                "{}°C ({}: {}°C)",
                max_temp,
                i18n::t("tcc_offset_str"),
                val
            ));
        }
    });
    tcc_row.add_suffix(&tcc_scale);
    tcc_row.add_suffix(&tcc_lbl);
    pwr_group.add(&tcc_row);

    page.append(&pwr_group);

    // ── Action Buttons Row ────────────────────────────────────
    let actions_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .halign(gtk::Align::End)
        .margin_top(4)
        .margin_bottom(12)
        .build();

    let default_pl1 = Rc::new(RefCell::new(45.0_f64));
    let default_pl2 = Rc::new(RefCell::new(95.0_f64));

    let reset_btn = gtk::Button::builder()
        .label("Restore initial power limits")
        .sensitive(false)
        .tooltip_text("Restore the first observed limits, which may include earlier tuning; these are not verified firmware defaults.")
        .css_classes(["ec-btn"])
        .build();
    let pl1_s_c = pl1_scale.clone();
    let pl2_s_c = pl2_scale.clone();
    let pl1_l_c = pl1_lbl.clone();
    let pl2_l_c = pl2_lbl.clone();
    let syncing_pl_reset = syncing_pl.clone();
    let def_pl1_reset = default_pl1.clone();
    let def_pl2_reset = default_pl2.clone();
    reset_btn.connect_clicked(move |_| {
        let def1_i = def_pl1_reset.borrow().round() as i32;
        let def2_i = (def_pl2_reset.borrow().round() as i32).max(def1_i);
        syncing_pl_reset.set(true);
        pl1_s_c.set_value(f64::from(def1_i));
        pl2_s_c.set_value(f64::from(def2_i));
        pl1_l_c.set_label(&format!("{} W", def1_i));
        pl2_l_c.set_label(&format!("{} W", def2_i));
        syncing_pl_reset.set(false);
        crate::daemon_client::reset_power_limits_sync(def1_i, def2_i);
    });

    let apply_btn = gtk::Button::builder()
        .label(i18n::t("apply_save"))
        .css_classes(["suggested-action"])
        .build();

    let core_val_c = core_val.clone();
    let core_s_apply = core_scale.clone();
    let pl1_s_apply = pl1_scale.clone();
    let pl2_s_apply = pl2_scale.clone();
    let cache_s_apply = cache_scale.clone();
    let tcc_s_apply = tcc_scale.clone();
    let v_locked_apply = is_voltage_locked.clone();
    let bios_managed_apply = is_bios_managed.clone();
    let tcc_locked_apply = is_tcc_locked.clone();
    let loaded_core_apply = loaded_core_mv.clone();
    let loaded_cache_apply = loaded_cache_mv.clone();
    let loaded_tcc_apply = loaded_tcc.clone();
    let warn_title_apply = warn_title.clone();
    let warn_desc_apply = warn_desc.clone();
    let badge_apply = status_badge.clone();
    apply_btn.connect_clicked(move |btn| {
        let core_mv = *core_val_c.borrow();
        let cache_mv = cache_s_apply.value().round() as i32;
        let pl1 = pl1_s_apply.value().round() as i32;
        let pl2 = pl2_s_apply.value().round() as i32;
        let tcc = tcc_s_apply.value().round() as i32;

        // Only call SetOffset when voltage controls are supported and changed (#313)
        let offsets_changed =
            core_mv != *loaded_core_apply.borrow() || cache_mv != *loaded_cache_apply.borrow();
        if sends_offsets(
            *v_locked_apply.borrow(),
            bios_managed_apply.get(),
            core_mv,
            offsets_changed,
        ) {
            let loaded_c = loaded_core_apply.clone();
            let loaded_ca = loaded_cache_apply.clone();
            let wt = warn_title_apply.clone();
            let wd = warn_desc_apply.clone();
            let bd = badge_apply.clone();
            let core_s = core_s_apply.clone();
            let bios_managed = bios_managed_apply.get();
            let root = btn.root();
            let (prev_core, prev_cache) = (*loaded_c.borrow(), *loaded_ca.borrow());
            glib::spawn_future_local(async move {
                if bios_managed {
                    // Say so before asking for the administrator password.
                    let state = crate::daemon_client::get_undervolt_state_async()
                        .await
                        .ok()
                        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
                        .unwrap_or_default();
                    if !offsets_changed {
                        // Sent only to have it guarded. The daemon may have
                        // reset it since this page was loaded.
                        if let Some(now) = newer_core_mv(&state, core_mv) {
                            core_s.set_value(f64::from(now));
                            *loaded_c.borrow_mut() = now;
                            let waiting = bios_reboot_pending(&state).unwrap_or(false);
                            show_bios_status(&wt, &wd, &bd, waiting, None);
                            return;
                        }
                    }
                    if let Some(refusal) = step_too_large(&state, core_mv) {
                        // Left where it was, the slider would look accepted.
                        core_s.set_value(f64::from(refusal.saved_mv));
                        *loaded_c.borrow_mut() = refusal.saved_mv;
                        let waiting = bios_reboot_pending(&state).unwrap_or(false);
                        show_bios_status(&wt, &wd, &bd, waiting, Some(&refusal.message));
                        crate::undervolt_trial::toast(root.as_ref(), &refusal.message);
                        return;
                    }
                }
                let r1 = crate::daemon_client::set_offset_async("core".to_string(), core_mv).await;
                let r2 =
                    crate::daemon_client::set_offset_async("cache".to_string(), cache_mv).await;
                let ok1 = r1.as_deref().is_ok_and(|s| s == "OK");
                let ok2 = r2.as_deref().is_ok_and(|s| s == "OK");
                // A refused password prompt is not a hardware lock (Security step 2).
                let denied = [&r1, &r2].iter().any(|r| {
                    r.as_ref()
                        .is_err_and(|e| crate::undervolt_trial::is_auth_error(&e.to_string()))
                });
                if ok1 && ok2 {
                    *loaded_c.borrow_mut() = core_mv;
                    *loaded_ca.borrow_mut() = cache_mv;
                    if bios_managed {
                        // Stored for the next boot: nothing to try out now.
                        let waiting = crate::daemon_client::get_undervolt_state_async()
                            .await
                            .ok()
                            .and_then(|json| serde_json::from_str(&json).ok())
                            .and_then(|state| bios_reboot_pending(&state))
                            .unwrap_or(true);
                        show_bios_status(&wt, &wd, &bd, waiting, None);
                        if waiting {
                            crate::undervolt_trial::toast(root.as_ref(), i18n::t("uv_bios_reboot"));
                        }
                        return;
                    }
                    // Large offsets are on trial: ask whether to keep them.
                    crate::undervolt_trial::offer_keep(
                        root, prev_core, prev_cache, loaded_c, loaded_ca,
                    )
                    .await;
                } else if denied {
                    crate::undervolt_trial::toast(root.as_ref(), i18n::t("uv_not_authorized"));
                } else if bios_managed {
                    crate::undervolt_trial::toast(root.as_ref(), i18n::t("uv_bios_failed"));
                } else {
                    wt.set_label(i18n::t("uv_lock_title"));
                    wd.set_label(i18n::t("uv_lock_desc"));
                    bd.set_label(i18n::t("msr_protected"));
                    bd.set_css_classes(&["badge-warn"]);
                }
            });
        }

        crate::daemon_client::set_power_limits_sync(pl1, pl2);

        // Only call SetTccOffset when TCC is unlocked and changed (#313)
        if !*tcc_locked_apply.borrow() && tcc != *loaded_tcc_apply.borrow() {
            crate::daemon_client::set_tcc_offset_sync(tcc);
            *loaded_tcc_apply.borrow_mut() = tcc;
        }
    });

    actions_box.append(&reset_btn);
    actions_box.append(&apply_btn);

    page.append(&actions_box);

    // ── Load current state from daemon (async) ────────────────
    let core_s_load = core_scale.clone();
    let core_lbl_load = core_lbl.clone();
    let core_val_load = core_val.clone();
    let is_amd_load = is_amd_state.clone();
    let cache_s_load = cache_scale.clone();
    let pl1_s_load = pl1_scale.clone();
    let pl2_s_load = pl2_scale.clone();
    let pl1_lbl_load = pl1_lbl.clone();
    let pl2_lbl_load = pl2_lbl.clone();
    let syncing_pl_load = syncing_pl.clone();
    let tcc_s_load = tcc_scale.clone();
    let tcc_lbl_load = tcc_lbl.clone();
    let tcc_row_load = tcc_row.clone();
    let pl1_row_load = pl1_row.clone();
    let pl2_row_load = pl2_row.clone();
    let badge_load = status_badge.clone();
    let reset_btn_load = reset_btn.clone();
    let def_pl1_load = default_pl1.clone();
    let def_pl2_load = default_pl2.clone();

    let cache_row_clone = cache_row.clone();
    let core_row_clone = core_row.clone();

    let warn_title_clone = warn_title.clone();
    let warn_desc_clone = warn_desc.clone();
    let volt_group_clone = volt_group.clone();

    let tj_max_load = tj_max_state.clone();
    let v_locked_load = is_voltage_locked.clone();
    let bios_managed_load = is_bios_managed.clone();
    let tcc_locked_load = is_tcc_locked.clone();
    let loaded_core_load = loaded_core_mv.clone();
    let loaded_cache_load = loaded_cache_mv.clone();
    let loaded_tcc_load = loaded_tcc.clone();

    glib::spawn_future_local(async move {
        // First check CPU lock
        let mut locked = false;
        let mut is_amd = false;
        let mut cpu_spec_str = String::new();
        if let Ok(hw_json) = crate::daemon_client::get_hardware_specs_async().await {
            if let Ok(hw) = serde_json::from_str::<crate::daemon_client::HardwareSpecs>(&hw_json) {
                cpu_spec_str = hw.cpu_spec.clone();
                is_amd = hw.cpu_spec.to_uppercase().contains("AMD");
                if is_cpu_locked(&hw.cpu_spec) {
                    locked = true;
                }
            }
        }

        if let Ok(json) = crate::daemon_client::get_undervolt_state_async().await {
            if let Ok(state) = serde_json::from_str::<serde_json::Value>(&json) {
                if let Some(amd_flag) = state.get("is_amd").and_then(|v| v.as_bool()) {
                    is_amd = amd_flag;
                }
                is_amd_load.set(is_amd);
                if let Some(v_locked) = state.get("voltage_locked").and_then(|v| v.as_bool()) {
                    locked = locked || v_locked;
                }
                let bios_waiting = bios_reboot_pending(&state);
                bios_managed_load.set(bios_waiting.is_some());
                if bios_waiting.is_some() {
                    // Locked at runtime, but adjustable through the BIOS.
                    locked = false;
                }
                *v_locked_load.borrow_mut() = locked;

                if let Some(tj) = state.get("tj_max").and_then(|v| v.as_i64()) {
                    *tj_max_load.borrow_mut() = tj as i32;
                }
                let tj = *tj_max_load.borrow();

                let co_supported = state
                    .get("co_supported")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let core_min = state
                    .get("core_min")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(if is_amd { -30.0 } else { -150.0 });
                let core_max = state
                    .get("core_max")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(if is_amd { 30.0 } else { 0.0 });
                let core_step = state
                    .get("core_step")
                    .and_then(|v| v.as_f64())
                    .filter(|&s| s >= 1.0)
                    .unwrap_or(if is_amd { 1.0 } else { 5.0 });
                let cache_min = state
                    .get("cache_min")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(-150.0);
                let cache_max = state
                    .get("cache_max")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let cache_step = state
                    .get("cache_step")
                    .and_then(|v| v.as_f64())
                    .filter(|&s| s >= 1.0)
                    .unwrap_or(5.0);
                let tcc_min = state.get("tcc_min").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let tcc_max = state
                    .get("tcc_max")
                    .and_then(|v| v.as_f64())
                    .filter(|&m| m >= tcc_min)
                    .unwrap_or(15.0);

                if core_max > core_min {
                    core_s_load.set_range(core_min, core_max);
                    core_s_load.set_increments(core_step, core_step * 5.0);
                } else {
                    core_s_load.set_sensitive(false);
                }
                if cache_max > cache_min {
                    cache_s_load.set_range(cache_min, cache_max);
                    cache_s_load.set_increments(cache_step, cache_step * 5.0);
                }
                if tcc_max > tcc_min {
                    tcc_s_load.set_range(tcc_min, tcc_max);
                }

                if let Some(waiting) = bios_waiting {
                    show_bios_status(
                        &warn_title_clone,
                        &warn_desc_clone,
                        &badge_load,
                        waiting,
                        None,
                    );
                    cache_row_clone.set_visible(false);
                    core_row_clone.set_subtitle(&format!(
                        "{} ({} mV – {} mV)",
                        i18n::t("core_offset_sub"),
                        core_min as i32,
                        core_max as i32
                    ));
                } else if locked && !is_amd {
                    warn_title_clone.set_label(i18n::t("uv_unsupported_title"));
                    warn_desc_clone
                        .set_label(&i18n::t("uv_unsupported_desc").replace("{}", &cpu_spec_str));
                    badge_load.set_label("Locked");
                    badge_load.set_css_classes(&["badge-err"]);
                    volt_group_clone.set_sensitive(false);
                } else if is_amd {
                    warn_title_clone.set_label("AMD Curve Optimizer & PBO");
                    if let Some(w) = state.get("warning").and_then(|v| v.as_str()) {
                        warn_desc_clone.set_label(w);
                        badge_load.set_label("RyzenAdj Missing");
                        badge_load.set_css_classes(&["badge-err"]);
                    } else {
                        warn_desc_clone
                            .set_label("RyzenAdj is managing Curve Optimizer and Power Limits.");
                        badge_load.set_label("RyzenAdj OK");
                        badge_load.set_css_classes(&["badge-ok"]);
                    }
                    cache_row_clone.set_visible(false);
                    core_row_clone.set_title("Curve Optimizer (All Core)");
                    if co_supported {
                        core_row_clone.set_subtitle(&format!(
                            "Negative values = Undervolt. Range: {} to +{} CO.",
                            core_min as i32, core_max as i32
                        ));
                    } else {
                        core_s_load.set_sensitive(false);
                        core_row_clone.set_subtitle(
                            "Curve Optimizer is not supported on this AMD Ryzen generation.",
                        );
                    }
                } else if state.get("lock_reason").and_then(|v| v.as_str())
                    == Some("kernel_lockdown")
                {
                    // Kernel lockdown blocks MSR writes (Security step 4).
                    warn_title_clone.set_label(i18n::t("uv_lock_title"));
                    warn_desc_clone.set_label(i18n::t("uv_lock_kernel_desc"));
                    badge_load.set_label(i18n::t("msr_protected"));
                    badge_load.set_css_classes(&["badge-warn"]);
                    volt_group_clone.set_sensitive(false);
                } else {
                    badge_load.set_label("MSR OK");
                    badge_load.set_css_classes(&["badge-ok"]);
                    core_row_clone.set_subtitle(&format!(
                        "{} ({} mV – {} mV)",
                        i18n::t("core_offset_sub"),
                        core_min as i32,
                        core_max as i32
                    ));
                    cache_row_clone.set_subtitle(&format!(
                        "{} ({} mV – {} mV)",
                        i18n::t("cache_offset_sub"),
                        cache_min as i32,
                        cache_max as i32
                    ));
                }

                let tcc_locked = state
                    .get("tcc_locked")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                *tcc_locked_load.borrow_mut() = tcc_locked;

                let core = state
                    .get("offsets")
                    .and_then(|v| v.get("core"))
                    .and_then(|v| v.as_f64())
                    .or_else(|| state.get("core").and_then(|v| v.as_f64()))
                    .unwrap_or(0.0);
                let clamped_core = core.clamp(core_min, core_max);
                core_s_load.set_value(clamped_core);
                *core_val_load.borrow_mut() = clamped_core.round() as i32;
                let current = current_core_mv(core, core_min, core_max, bios_waiting.is_some());
                *loaded_core_load.borrow_mut() = current;
                core_lbl_load.set_label(&format_core_offset_label(current, is_amd));

                if let Some(cache) = state
                    .get("offsets")
                    .and_then(|v| v.get("cache"))
                    .and_then(|v| v.as_f64())
                    .or_else(|| state.get("cache").and_then(|v| v.as_f64()))
                {
                    let clamped_cache = cache.clamp(cache_min, cache_max);
                    cache_s_load.set_value(clamped_cache);
                    *loaded_cache_load.borrow_mut() = clamped_cache.round() as i32;
                }

                let effective_tcc = state
                    .get("hw_tcc_offset")
                    .and_then(|v| v.as_f64())
                    .or_else(|| state.get("tcc_offset").and_then(|v| v.as_f64()))
                    .unwrap_or(0.0)
                    .clamp(tcc_min, tcc_max);
                let saved_tcc = state.get("saved_tcc_offset").and_then(|v| v.as_i64());

                tcc_s_load.set_value(effective_tcc);
                *loaded_tcc_load.borrow_mut() = effective_tcc.round() as i32;

                let target_temp = tj - (effective_tcc.round() as i32);
                if tcc_locked {
                    tcc_s_load.set_sensitive(false);
                    tcc_lbl_load.set_label(&format!(
                        "{}°C ({}: {}°C · Locked)",
                        target_temp,
                        i18n::t("tcc_offset_str"),
                        effective_tcc.round() as i32
                    ));
                    let lock_note = if let Some(saved) = saved_tcc {
                        if saved != effective_tcc.round() as i64 {
                            format!(
                                "TjMax: {}°C · Hardware TCC offset is locked at {}°C by firmware (effective target: {}°C; saved config: {}°C).",
                                tj,
                                effective_tcc.round() as i32,
                                target_temp,
                                saved
                            )
                        } else {
                            format!(
                                "TjMax: {}°C · Hardware TCC offset is locked at {}°C by firmware (effective target: {}°C).",
                                tj,
                                effective_tcc.round() as i32,
                                target_temp
                            )
                        }
                    } else {
                        format!(
                            "TjMax: {}°C · Hardware TCC offset is locked at {}°C by firmware (effective target: {}°C).",
                            tj,
                            effective_tcc.round() as i32,
                            target_temp
                        )
                    };
                    tcc_row_load.set_subtitle(&lock_note);
                } else {
                    tcc_lbl_load.set_label(&format!(
                        "{}°C ({}: {}°C)",
                        target_temp,
                        i18n::t("tcc_offset_str"),
                        effective_tcc.round() as i32
                    ));
                    let min_target = tj - (tcc_max.round() as i32);
                    tcc_row_load.set_subtitle(&format!(
                        "{} (TjMax: {}°C · {}°C–{}°C)",
                        i18n::t("tcc_sub"),
                        tj,
                        min_target,
                        tj
                    ));
                }
            }
        }

        // Load Power Limits separately
        if let Ok(json) = crate::daemon_client::get_power_profile_raw_async().await {
            if let Ok(state) = serde_json::from_str::<serde_json::Value>(&json) {
                reset_btn_load.set_sensitive(
                    state
                        .get("baseline_available")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                );
                let pl1_min = state
                    .get("pl1_min_w")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(15.0);
                let pl1_max = state
                    .get("pl1_max_w")
                    .and_then(|v| v.as_f64())
                    .filter(|&m| m > pl1_min)
                    .unwrap_or(160.0);
                let pl2_min = state
                    .get("pl2_min_w")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(25.0);
                let pl2_max = state
                    .get("pl2_max_w")
                    .and_then(|v| v.as_f64())
                    .filter(|&m| m > pl2_min)
                    .unwrap_or(200.0);

                syncing_pl_load.set(true);
                if pl1_max > pl1_min {
                    pl1_s_load.set_range(pl1_min, pl1_max);
                }
                if pl2_max > pl2_min {
                    pl2_s_load.set_range(pl2_min, pl2_max);
                }

                let boot_pl1 = state.get("boot_pl1_w").and_then(|v| v.as_f64());
                if let Some(b1) = boot_pl1 {
                    *def_pl1_load.borrow_mut() = b1.clamp(pl1_min, pl1_max);
                }
                pl1_row_load.set_subtitle(&format_power_sub("pl1_sub", pl1_min, pl1_max, boot_pl1));

                let boot_pl2 = state.get("boot_pl2_w").and_then(|v| v.as_f64());
                if let Some(b2) = boot_pl2 {
                    *def_pl2_load.borrow_mut() = b2.clamp(pl2_min, pl2_max);
                }
                pl2_row_load.set_subtitle(&format_power_sub("pl2_sub", pl2_min, pl2_max, boot_pl2));

                if let Some(pl1) = state.get("pl1_w").and_then(|v| v.as_f64()) {
                    pl1_s_load.set_value(pl1.clamp(pl1_min, pl1_max));
                }
                if let Some(pl2) = state.get("pl2_w").and_then(|v| v.as_f64()) {
                    pl2_s_load.set_value(pl2.clamp(pl2_min, pl2_max));
                }
                pl1_lbl_load.set_label(&format!("{} W", pl1_s_load.value().round() as i32));
                pl2_lbl_load.set_label(&format!("{} W", pl2_s_load.value().round() as i32));
                syncing_pl_load.set(false);
            }
        }
    });

    page
}

/// Voltage control through the HP BIOS (`backend` in the daemon's undervolt
/// state): whether a stored offset still waits for a reboot. `None` when the
/// offsets are applied directly.
fn bios_reboot_pending(state: &serde_json::Value) -> Option<bool> {
    (state.get("backend")?.as_str()? == "bios").then(|| {
        state
            .get("reboot_pending")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    })
}

/// Whether Apply sends the voltage offsets to the daemon. The BIOS may hold an
/// offset set in another tool: applying it unchanged still tells the daemon to
/// guard it against crashes.
fn sends_offsets(locked: bool, bios_managed: bool, core_mv: i32, changed: bool) -> bool {
    !locked && (changed || (bios_managed && core_mv != 0))
}

/// What an untouched slider should show instead, or `None` if it is up to date
/// and Apply may send it.
fn newer_core_mv(state: &serde_json::Value, shown_mv: i32) -> Option<i32> {
    let stored = state
        .get("offsets")
        .and_then(|offsets| offsets.get("core"))
        .and_then(|core| core.as_i64())
        .map(|core| core as i32);
    match stored {
        Some(stored) if stored == shown_mv => None,
        // Unknown: keep the slider, but don't send it.
        stored => Some(stored.unwrap_or(shown_mv)),
    }
}

/// The core offset that counts as the current one, so that Apply can tell
/// whether the slider asks for a change.
fn current_core_mv(stored: f64, min: f64, max: f64, bios_managed: bool) -> i32 {
    // What the BIOS has counts, even an overvolt that the slider can't show.
    let current = if bios_managed {
        stored
    } else {
        stored.clamp(min, max)
    };
    current.round() as i32
}

/// An offset the daemon would not store for now.
struct Refusal {
    message: String,
    /// The offset that stays stored instead.
    saved_mv: i32,
}

/// Why the daemon would refuse this offset for now, if it would.
fn step_too_large(state: &serde_json::Value, core_mv: i32) -> Option<Refusal> {
    let lowest = state.get("core_min_before_reboot")?.as_i64()?;
    let saved = state.get("offsets")?.get("core")?.as_i64()?;
    (i64::from(core_mv) < lowest).then(|| Refusal {
        message: i18n::t("uv_bios_step").replace("{}", &lowest.to_string()),
        saved_mv: saved as i32,
    })
}

/// Banner text while the BIOS manages the offset. `refused` says why the last
/// Apply saved nothing.
fn bios_banner(reboot_pending: bool, refused: Option<&str>) -> String {
    let reboot = reboot_pending.then(|| i18n::t("uv_bios_reboot"));
    [refused, reboot, Some(i18n::t("uv_bios_desc"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

fn show_bios_status(
    title: &gtk::Label,
    desc: &gtk::Label,
    badge: &gtk::Label,
    reboot_pending: bool,
    refused: Option<&str>,
) {
    title.set_label(i18n::t("uv_bios_title"));
    desc.set_label(&bios_banner(reboot_pending, refused));
    if refused.is_some() {
        badge.set_label(i18n::t("uv_bios_not_saved_badge"));
        badge.set_css_classes(&["badge-warn"]);
    } else if reboot_pending {
        badge.set_label(i18n::t("uv_bios_reboot_badge"));
        badge.set_css_classes(&["badge-warn"]);
    } else {
        badge.set_label("BIOS OK");
        badge.set_css_classes(&["badge-ok"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bios_route_is_read_from_the_daemon_state() {
        let waiting = json!({"backend": "bios", "reboot_pending": true});
        assert_eq!(bios_reboot_pending(&waiting), Some(true));
        let applied = json!({"backend": "bios", "reboot_pending": false});
        assert_eq!(bios_reboot_pending(&applied), Some(false));
        assert_eq!(bios_reboot_pending(&json!({"backend": "msr"})), None);
        // A daemon from before the BIOS route reports no backend.
        assert_eq!(bios_reboot_pending(&json!({"available": true})), None);
    }

    #[test]
    fn an_untouched_slider_does_not_bring_back_an_offset_that_was_reset() {
        let state = |mv: i32| json!({"backend": "bios", "offsets": {"core": mv}});
        // The crash guard reset it while the page was open.
        assert_eq!(newer_core_mv(&state(0), -100), Some(0));
        assert_eq!(newer_core_mv(&state(-100), -100), None);
        // The daemon didn't say: leave everything as it is.
        assert_eq!(newer_core_mv(&json!(null), -100), Some(-100));
    }

    #[test]
    fn a_stored_overvolt_can_be_removed() {
        // The slider can only show 0, so 0 has to count as a change.
        let current = current_core_mv(25.0, -175.0, 0.0, true);
        assert_eq!(current, 25);
        assert!(sends_offsets(false, true, 0, current != 0));
        assert_eq!(current_core_mv(-137.0, -175.0, 0.0, true), -137);
        // Set at runtime, the slider's limits apply.
        assert_eq!(current_core_mv(25.0, -175.0, 0.0, false), 0);
    }

    #[test]
    fn apply_registers_a_bios_offset_that_was_set_elsewhere() {
        // The slider already shows it, but the daemon only guards offsets that
        // were applied here.
        assert!(sends_offsets(false, true, -135, false));
        assert!(!sends_offsets(false, true, 0, false), "nothing to guard");
        assert!(sends_offsets(false, true, 0, true), "removing it");
    }

    #[test]
    fn apply_sends_direct_offsets_only_when_changed() {
        assert!(sends_offsets(false, false, -50, true));
        assert!(!sends_offsets(false, false, -50, false));
        assert!(!sends_offsets(true, false, -50, true), "locked CPU");
    }

    #[test]
    fn too_large_a_step_names_the_lowest_offset_for_now() {
        assert_ne!(
            i18n::t("uv_bios_step"),
            "uv_bios_step",
            "missing translation"
        );
        let state = json!({
            "backend": "bios", "core_min_before_reboot": -50, "offsets": {"core": -20}
        });
        let refusal = step_too_large(&state, -51).expect("refused");
        assert!(refusal.message.contains("-50 mV"), "{}", refusal.message);
        assert_eq!(refusal.saved_mv, -20, "the slider goes back to this");
        assert!(step_too_large(&state, -50).is_none());
        // Offsets applied directly have no such limit.
        let direct = json!({"backend": "msr", "core_min_before_reboot": null});
        assert!(step_too_large(&direct, -150).is_none());
    }

    #[test]
    fn a_refusal_stays_in_the_banner() {
        let banner = bios_banner(false, Some("Not saved."));
        assert!(banner.starts_with("Not saved."), "{banner}");
        assert!(banner.contains(i18n::t("uv_bios_desc")));
        // An earlier change can still be waiting for its reboot.
        assert!(bios_banner(true, Some("Not saved.")).contains(i18n::t("uv_bios_reboot")));
        let badge = i18n::t("uv_bios_not_saved_badge");
        assert_ne!(badge, "uv_bios_not_saved_badge", "missing translation");
    }

    #[test]
    fn banner_asks_for_a_reboot_only_when_one_is_needed() {
        let reboot = i18n::t("uv_bios_reboot");
        assert_ne!(reboot, "uv_bios_reboot", "missing translation");
        assert!(bios_banner(true, None).contains(reboot));
        assert!(!bios_banner(false, None).contains(reboot));
        assert!(bios_banner(false, None).contains(i18n::t("uv_bios_desc")));
    }

    #[test]
    fn battery_limit_description_covers_deadband_and_edge_states() {
        let mut st = BatteryLimitViewState {
            supported: true,
            enabled: true,
            bypass: false,
            native_only: false,
            off_hold_supported: true,
            limiter_state: "limiting".to_string(),
            stop: 85,
            start: 70,
            cap: Some(80),
            ac_online: true,
        };
        let deadband_lim = format_battery_limit_description(&st);
        assert!(
            deadband_lim.contains("80%")
                && deadband_lim.contains("70%")
                && deadband_lim.contains("85%")
        );

        st.cap = None;
        let paused_no_cap = format_battery_limit_description(&st);
        assert!(paused_no_cap.contains("70%") && paused_no_cap.contains("85%"));

        st.cap = Some(85);
        assert!(format_battery_limit_description(&st).contains("85%"));

        st.limiter_state = "charging".to_string();
        st.cap = Some(84);
        let deadband_chg = format_battery_limit_description(&st);
        assert!(
            deadband_chg.contains("84%")
                && deadband_chg.contains("85%")
                && deadband_chg.contains("70%")
        );

        st.cap = Some(65);
        let below_chg = format_battery_limit_description(&st);
        assert!(below_chg.contains("65%") && below_chg.contains("85%"));

        st.cap = None;
        let chg_no_cap = format_battery_limit_description(&st);
        assert!(
            chg_no_cap
                == i18n::t("battery_limit_desc_charging_range")
                    .replace("{start}", "70")
                    .replace("{stop}", "85")
        );

        st.cap = Some(86);
        let chg_above = format_battery_limit_description(&st);
        assert!(!chg_above.contains("86%") && chg_above.contains("85%"));

        st.limiter_state = "limiting".to_string();
        st.cap = Some(68);
        let paused_below = format_battery_limit_description(&st);
        assert!(paused_below.contains("68%") && paused_below.contains("70%"));
        assert!(!paused_below.contains("deadband") && !paused_below.contains("缓冲区间"));

        st.ac_online = false;
        assert!(format_battery_limit_description(&st).contains("70%"));

        st.ac_online = true;
        st.native_only = true;
        assert!(format_battery_limit_description(&st).contains("85%"));
        assert!(!st.shows_band());

        st.native_only = false;
        st.bypass = true;
        assert!(format_battery_limit_description(&st).contains("100%"));

        st.bypass = false;
        st.enabled = false;
        assert!(format_battery_limit_description(&st).contains("100%"));

        st.supported = false;
        assert_eq!(
            format_battery_limit_description(&st),
            i18n::t("battery_limit_desc_unsupported")
        );
    }

    #[test]
    fn bullet_bar_labels_never_overlap_across_widths_and_gaps() {
        let approx_width = |s: &str| s.chars().count() as f64 * 6.5;
        let cases = [
            (70, 85),
            (80, 85),
            (84, 85),
            (85, 95),
            (20, 50),
            (20, 21),
            (94, 95),
        ];
        for width in [200.0, 360.0, 500.0, 650.0, 800.0] {
            for (start, stop) in cases {
                let labels = layout_bullet_labels(start, stop, width, approx_width);
                assert!(!labels.is_empty());
                for (i, a) in labels.iter().enumerate() {
                    assert!(a.left >= -0.01 && a.right <= width + 0.01);
                    for b in &labels[i + 1..] {
                        assert!(
                            a.right + 4.0 <= b.left || a.left >= b.right + 4.0,
                            "overlap at w={width} {start}-{stop}: {a:?} vs {b:?}"
                        );
                    }
                }
            }
        }
        // At w=500 with 85-95%, 95% must win over 100%.
        let edge_case = layout_bullet_labels(85, 95, 500.0, approx_width);
        assert!(edge_case.iter().any(|l| l.text == "95%"));
        assert!(!edge_case.iter().any(|l| l.text == "100%"));
        // At w=500 with 84-85%, start and stop merge into a single combined label.
        let tight = layout_bullet_labels(84, 85, 500.0, approx_width);
        assert!(tight.iter().any(|l| l.kind == BulletLabelKind::Combined));
    }

    #[test]
    fn bullet_bar_render_keeps_green_fill_pure_and_writes_optional_sheet() {
        let pixel_rgb = |surf: &mut gtk::cairo::ImageSurface, x: i32, y: i32| -> (u8, u8, u8) {
            let stride = surf.stride() as usize;
            let data = surf.data().unwrap();
            let idx = y as usize * stride + x as usize * 4;
            // ARgb32 is native-endian BGRA on little-endian hosts.
            (data[idx + 2], data[idx + 1], data[idx])
        };

        for dark in [false, true] {
            let fg = if dark {
                (0.93, 0.93, 0.94)
            } else {
                (0.14, 0.14, 0.16)
            };
            let bg = if dark {
                (0.188, 0.180, 0.200)
            } else {
                (0.949, 0.933, 0.953)
            };

            let st_full = BatteryLimitViewState {
                supported: true,
                enabled: true,
                bypass: false,
                native_only: false,
                off_hold_supported: true,
                limiter_state: "limiting".to_string(),
                stop: 85,
                start: 70,
                cap: Some(85),
                ac_online: true,
            };
            let mut s_full = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 500, 38)
                .expect("create surface");
            {
                let cr = gtk::cairo::Context::new(&s_full).expect("create context");
                cr.set_source_rgb(bg.0, bg.1, bg.2);
                cr.paint().expect("paint bg");
                render_battery_bullet_bar(&cr, 500, 38, &st_full, dark, fg, bg);
            }
            // Pure green fill at x=30% and inside 70-85% deadband at x=77% must match identically.
            assert_eq!(
                pixel_rgb(&mut s_full, 150, 11),
                pixel_rgb(&mut s_full, 385, 11)
            );
            // Tick casing at x=70% (350) must clearly differ from adjacent pure green (340).
            assert_ne!(
                pixel_rgb(&mut s_full, 350, 11),
                pixel_rgb(&mut s_full, 340, 11)
            );

            // At cap=80% inside 70-85%, empty deadband (82%) must differ from plain empty track (92%).
            let mut st_dead = st_full;
            st_dead.cap = Some(80);
            let mut s_dead = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 500, 38)
                .expect("create surface");
            {
                let cr = gtk::cairo::Context::new(&s_dead).expect("create context");
                cr.set_source_rgb(bg.0, bg.1, bg.2);
                cr.paint().expect("paint bg");
                render_battery_bullet_bar(&cr, 500, 38, &st_dead, dark, fg, bg);
            }
            assert_ne!(
                pixel_rgb(&mut s_dead, 412, 11),
                pixel_rgb(&mut s_dead, 460, 11)
            );
        }

        if let Ok(out_path) = std::env::var("OMEN_RENDER_BULLET_SHEET") {
            struct SheetCase<'a> {
                label: &'a str,
                bar_w: i32,
                start: u32,
                stop: u32,
                cap: Option<u8>,
                enabled: bool,
            }
            let scenarios = [
                SheetCase {
                    label: "70-85 @ 85% w=500",
                    bar_w: 500,
                    start: 70,
                    stop: 85,
                    cap: Some(85),
                    enabled: true,
                },
                SheetCase {
                    label: "70-85 @ 80% w=500",
                    bar_w: 500,
                    start: 70,
                    stop: 85,
                    cap: Some(80),
                    enabled: true,
                },
                SheetCase {
                    label: "80-85 @ 85% w=500",
                    bar_w: 500,
                    start: 80,
                    stop: 85,
                    cap: Some(85),
                    enabled: true,
                },
                SheetCase {
                    label: "84-85 @ 85% w=500",
                    bar_w: 500,
                    start: 84,
                    stop: 85,
                    cap: Some(85),
                    enabled: true,
                },
                SheetCase {
                    label: "85-95 @ 95% w=650",
                    bar_w: 650,
                    start: 85,
                    stop: 95,
                    cap: Some(95),
                    enabled: true,
                },
                SheetCase {
                    label: "85-95 @ 95% w=500",
                    bar_w: 500,
                    start: 85,
                    stop: 95,
                    cap: Some(95),
                    enabled: true,
                },
                SheetCase {
                    label: "85-95 @ 95% w=360",
                    bar_w: 360,
                    start: 85,
                    stop: 95,
                    cap: Some(95),
                    enabled: true,
                },
                SheetCase {
                    label: "70-85 @ 2%  w=500",
                    bar_w: 500,
                    start: 70,
                    stop: 85,
                    cap: Some(2),
                    enabled: true,
                },
                SheetCase {
                    label: "70-85 @ None w=500",
                    bar_w: 500,
                    start: 70,
                    stop: 85,
                    cap: None,
                    enabled: true,
                },
                SheetCase {
                    label: "off   @ 85% w=500",
                    bar_w: 500,
                    start: 70,
                    stop: 85,
                    cap: Some(85),
                    enabled: false,
                },
            ];
            let sheet_w = 1380;
            let row_h = 64;
            let sheet_h = 46 + scenarios.len() as i32 * row_h;
            let mut sheet =
                gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, sheet_w, sheet_h)
                    .expect("create sheet");
            {
                let cr = gtk::cairo::Context::new(&sheet).expect("create ctx");
                cr.set_source_rgb(0.10, 0.10, 0.11);
                cr.paint().expect("paint sheet bg");
                cr.set_source_rgb(0.92, 0.92, 0.94);
                cr.set_font_size(12.5);
                cr.move_to(20.0, 26.0);
                let _ = cr.show_text(
                    "Actual Rust render_battery_bullet_bar Contact Sheet | Light (left) vs Dark (right)",
                );

                for (idx, case) in scenarios.iter().enumerate() {
                    let y = 44 + idx as i32 * row_h;
                    cr.set_source_rgb(0.75, 0.76, 0.80);
                    cr.set_font_size(11.0);
                    cr.move_to(20.0, y as f64 + 10.0);
                    let _ = cr.show_text(case.label);

                    let st = BatteryLimitViewState {
                        supported: true,
                        enabled: case.enabled,
                        bypass: false,
                        native_only: false,
                        off_hold_supported: true,
                        limiter_state: "limiting".to_string(),
                        stop: case.stop,
                        start: case.start,
                        cap: case.cap,
                        ac_online: true,
                    };
                    let bar_h = if st.shows_band() { 38 } else { 20 };
                    for (dark, ox) in [(false, 20.0), (true, 700.0)] {
                        let fg = if dark {
                            (0.93, 0.93, 0.94)
                        } else {
                            (0.14, 0.14, 0.16)
                        };
                        let bg = if dark {
                            (0.188, 0.180, 0.200)
                        } else {
                            (0.949, 0.933, 0.953)
                        };
                        let _ = cr.save();
                        cr.translate(ox, y as f64 + 16.0);
                        cr.set_source_rgb(bg.0, bg.1, bg.2);
                        cr.rectangle(-8.0, -4.0, case.bar_w as f64 + 16.0, bar_h as f64 + 8.0);
                        let _ = cr.fill();
                        render_battery_bullet_bar(&cr, case.bar_w, bar_h, &st, dark, fg, bg);
                        let _ = cr.restore();
                    }
                }
            }
            use std::io::Write;
            let stride = sheet.stride() as usize;
            let data = sheet.data().expect("sheet pixels");
            let mut rgb = Vec::with_capacity((sheet_w * sheet_h * 3) as usize);
            for y in 0..sheet_h as usize {
                for x in 0..sheet_w as usize {
                    let i = y * stride + x * 4;
                    rgb.push(data[i + 2]);
                    rgb.push(data[i + 1]);
                    rgb.push(data[i]);
                }
            }
            let mut file = std::fs::File::create(out_path).expect("create ppm");
            write!(file, "P6\n{sheet_w} {sheet_h}\n255\n").expect("write header");
            file.write_all(&rgb).expect("write pixels");
        }
    }

    #[test]
    fn battery_source_text_stays_concise_without_duplicating_band() {
        let mut st = BatteryLimitViewState {
            supported: true,
            enabled: true,
            bypass: false,
            native_only: false,
            off_hold_supported: true,
            limiter_state: "limiting".to_string(),
            stop: 85,
            start: 70,
            cap: Some(80),
            ac_online: true,
        };
        assert_eq!(
            format_battery_source_text(true, Some(85), &st),
            i18n::t("mon_ac_adapter")
        );

        st.native_only = true;
        let native = format_battery_source_text(true, Some(85), &st);
        assert!(native.contains("85%") && !native.contains("70%"));
    }
}

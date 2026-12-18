use anyhow::{ensure, Context, Result};
use omen_types::{HardwareSpecs, SysMonProxy};
use serde::Deserialize;

const BOARDS: &str = include_str!("../../../omen-space-daemon/src/boards.json");

#[derive(Deserialize)]
struct Database {
    models: Vec<Model>,
    verified_boards: Vec<String>,
}

#[derive(Deserialize)]
struct Model {
    product_id: String,
    model_name: String,
    #[serde(flatten)]
    fields: serde_json::Map<String, serde_json::Value>,
}

const FEATURES: &[(&str, &str)] = &[
    ("Fan curves", "supports_fan_curves"),
    ("Independent fans", "supports_independent_fan_curves"),
    ("RPM readback", "supports_rpm_readback"),
    ("Performance modes", "supports_performance_modes"),
    ("Battery care", "supports_battery_care"),
    ("GPU MUX", "has_mux_switch"),
    ("Four-zone RGB", "has_four_zone_rgb"),
    ("Per-key RGB", "has_per_key_rgb"),
];

pub async fn local(conn: &zbus::Connection) -> Result<()> {
    let proxy = SysMonProxy::new(conn).await?;
    let json = proxy.get_hardware_specs().await.context("Cannot read board ID from OMEN Space. Try omen-cli compatibility <BOARD> for offline lookup")?;
    let specs: HardwareSpecs = serde_json::from_str(&json)?;
    show(&specs.board_name)
}

pub fn show(id: &str) -> Result<()> {
    let db: Database = serde_json::from_str(BOARDS)?;
    println!("{}", report(&db, id)?);
    Ok(())
}

fn report(db: &Database, id: &str) -> Result<String> {
    let id = id.trim();
    ensure!(
        !id.is_empty(),
        "Missing board ID. Try omen-cli compatibility <BOARD>"
    );
    let Some(model) = db
        .models
        .iter()
        .find(|m| m.product_id.eq_ignore_ascii_case(id))
    else {
        return Ok("Board not listed. Feature support is unknown. You can submit a hardware report from Diagnostics.".into());
    };
    let status = if db
        .verified_boards
        .iter()
        .any(|v| v.eq_ignore_ascii_case(id))
    {
        "Community verified"
    } else {
        "Listed, awaiting verification"
    };
    let mut lines = vec![format!(
        "{} ({}) — {status}",
        model.model_name, model.product_id
    )];
    for &(label, key) in FEATURES {
        let value = match model.fields.get(key).and_then(|v| v.as_bool()) {
            Some(true) => "Yes",
            Some(false) => "No",
            None => "Unknown",
        };
        lines.push(format!("{label:<20} {value}"));
    }
    lines.push("Database estimates only. Firmware, kernel and driver support can vary.".into());
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_database_matches_exact_board_only() {
        let db: Database = serde_json::from_str(BOARDS).unwrap();
        let summary = report(&db, " 88f7\n").unwrap();
        assert!(summary.contains("Community verified"));
        assert!(summary
            .lines()
            .any(|l| l.starts_with("Fan curves") && l.ends_with("Yes")));
        assert!(report(&db, "88F").unwrap().contains("not listed"));
        assert!(report(&db, "  ").is_err());
    }

    #[test]
    fn unverified_and_missing_flags_are_distinct_from_no() {
        let db: Database = serde_json::from_str(r#"{"models":[{"product_id":"A","model_name":"Test","has_mux_switch":false}],"verified_boards":[]}"#).unwrap();
        let s = report(&db, "a").unwrap();
        assert!(s.contains("awaiting verification"));
        assert!(s
            .lines()
            .any(|l| l.starts_with("GPU MUX") && l.ends_with("No")));
        assert!(s
            .lines()
            .any(|l| l.starts_with("Battery care") && l.ends_with("Unknown")));
    }
}

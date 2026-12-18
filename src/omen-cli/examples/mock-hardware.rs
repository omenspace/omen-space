//! Development-only D-Bus service. Launch with tools/mock.py.
use anyhow::{ensure, Result};
use omen_types::{BatteryStatus, BatteryTelemetry, HardwareSpecs, SystemStats};
use serde_json::json;
use std::{env, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use zbus::{connection::Builder, interface, object_server::SignalEmitter};

struct Machine {
    tick: u32,
    mode: String,
    profile: String,
}

impl Machine {
    fn rpm(&self) -> i32 {
        if self.mode == "max" {
            5400
        } else {
            1800 + (self.tick % 20) as i32 * 40
        }
    }

    fn sample(&self) -> SystemStats {
        let load = 35.0 + (self.tick as f64 / 5.0).sin() * 25.0;
        let watts = load
            * if self.profile == "performance" {
                0.9
            } else {
                0.5
            };
        SystemStats {
            cpu_temp: 39 + (load / 2.0) as i32,
            cpu_load: load,
            cpu_pwr: watts,
            gpu_temp: 48,
            gpu_load: 12.0,
            gpu_pwr: 10.0,
            gpu_sample_state: omen_types::GpuSampleState::Active,
            total_pwr: watts + 18.0,
            fan_rpm: self.rpm(),
            fan1_rpm: self.rpm(),
            fan2_rpm: self.rpm(),
            ram_used_gb: 6.0,
            ram_total_gb: 16.0,
            ram_frac: 0.375,
            disk_used_gb: 128.0,
            disk_total_gb: 512.0,
            disk_frac: 0.25,
            board_verified: true,
            battery: Some(BatteryTelemetry {
                name: "MOCK-BAT0".into(),
                status: BatteryStatus::Discharging,
                charge_pct: 72,
                health_pct: Some(92.5),
                energy_full_wh: Some(74.0),
                energy_design_wh: Some(80.0),
                energy_now_wh: Some(53.28),
                power_w: watts + 18.0,
                cycle_count: Some(128),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

type Shared = Arc<Mutex<Machine>>;
struct Monitor(Shared);
struct Fan(Shared);
struct Power(Shared);
struct Platform;

#[interface(name = "org.hp.omen.SysMon")]
impl Monitor {
    async fn get_hardware_specs(&self) -> String {
        json!(HardwareSpecs {
            product_name: "OMEN Space · Simulated hardware".into(),
            board_name: "88F7".into(),
            cpu_spec: "Simulated CPU".into(),
            gpu_spec: "Simulated GPU".into(),
            battery_spec: "74 Wh Li-ion".into(),
            ..Default::default()
        })
        .to_string()
    }

    async fn get_diagnostics(&self) -> String {
        json!(self.0.lock().await.sample()).to_string()
    }

    async fn watch_network(&self) {}

    #[zbus(signal)]
    async fn telemetry_updated(ctxt: &SignalEmitter<'_>, json_stats: &str) -> zbus::Result<()>;
}

#[interface(name = "org.hp.omen.Platform")]
impl Platform {
    async fn ping(&self) -> String {
        "OK".into()
    }
    async fn get_battery_limit_state(&self) -> String {
        json!({"supported": false}).to_string()
    }
}

#[interface(name = "org.hp.omen.Fan")]
impl Fan {
    async fn get_fan_mode(&self) -> String {
        self.0.lock().await.mode.clone()
    }

    async fn set_fan_mode(&self, mode: &str) -> String {
        if !matches!(mode, "auto" | "max" | "ec") {
            return "FAIL".into();
        }
        self.0.lock().await.mode = mode.into();
        "OK".into()
    }

    async fn get_fan_info(&self) -> String {
        let state = self.0.lock().await;
        let fan = json!({"current": state.rpm(), "target": state.rpm(), "max": 5400});
        json!({"mode": state.mode,"available":true, "fan_count":2,
            "fans":{"1":fan,"2":fan}})
        .to_string()
    }
}

#[interface(name = "org.hp.omen.Power")]
impl Power {
    async fn get_power_profile(&self) -> String {
        let state = self.0.lock().await;
        json!({"available":true, "active": state.profile,
            "profiles":["power-saver","balanced","performance"]})
        .to_string()
    }

    async fn set_power_profile(&self, profile: &str) -> String {
        if !matches!(profile, "balanced" | "performance" | "power-saver") {
            return "FAIL".into();
        }
        self.0.lock().await.profile = profile.into();
        "OK".into()
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let address = env::var("OMEN_MOCK_BUS")?;
    ensure!(
        !address.is_empty()
            && address == env::var("DBUS_SESSION_BUS_ADDRESS")?
            && address == env::var("DBUS_SYSTEM_BUS_ADDRESS")?,
        "Use tools/mock.py to start a private bus"
    );
    let shared = Arc::new(Mutex::new(Machine {
        tick: 0,
        mode: "auto".into(),
        profile: "balanced".into(),
    }));
    let conn = Builder::session()?
        .name("org.hp.omen")?
        .serve_at("/org/hp/omen/SysMon", Monitor(shared.clone()))?
        .serve_at("/org/hp/omen/Fan", Fan(shared.clone()))?
        .serve_at("/org/hp/omen/Power", Power(shared.clone()))?
        .serve_at("/org/hp/omen/Platform", Platform)?
        .build()
        .await?;
    let monitor = conn
        .object_server()
        .interface::<_, Monitor>("/org/hp/omen/SysMon")
        .await?;
    println!("READY");
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let stats = {
            let mut state = shared.lock().await;
            state.tick = state.tick.wrapping_add(1);
            state.sample()
        };
        Monitor::telemetry_updated(monitor.signal_emitter(), &serde_json::to_string(&stats)?)
            .await?;
    }
}

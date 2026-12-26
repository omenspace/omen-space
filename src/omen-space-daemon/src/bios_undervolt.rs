//! CPU core voltage offset stored in the HP BIOS.
//!
//! Some HP BIOSes lock the voltage registers (MSR 0x150) at boot, so an offset
//! written at runtime is ignored. They apply an offset of their own first,
//! which Omen Gaming Hub sets over WMI. `hp-wmi` exposes it as
//! `cpu_core_voltage_offset_mv`, on boards where that has been verified.
//!
//! The BIOS keeps the value and applies it on every boot, so a change needs a
//! reboot and stays until it is changed again.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const SYSFS_PATH: &str = "/sys/devices/platform/hp-wmi/cpu_core_voltage_offset_mv";
const BOOT_RECORD_PATH: &str = "/var/lib/omen-space-daemon/bios_undervolt_boot.json";

/// Lowest offset accepted (mV); the driver enforces the same limit.
pub(crate) const MIN_MV: i32 = -200;

/// How far (mV) one reboot may lower the offset.
const MAX_STEP_MV: i32 = 50;

const READ_ATTEMPTS: u32 = 5;
const READ_RETRY_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub(crate) struct BiosUndervolt {
    path: PathBuf,
    /// Keeps `at_boot` when the daemon is restarted.
    boot_record: PathBuf,
    boot_id: String,
    at_boot: Arc<OnceLock<i32>>,
}

#[derive(Serialize, Deserialize)]
struct BootRecord {
    boot_id: String,
    core_mv: i32,
}

impl BiosUndervolt {
    pub(crate) fn system() -> Self {
        let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id");
        Self {
            path: SYSFS_PATH.into(),
            boot_record: BOOT_RECORD_PATH.into(),
            boot_id: boot_id.unwrap_or_default().trim().to_string(),
            at_boot: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn at(path: &Path, boot_id: &str) -> Self {
        Self {
            path: path.to_path_buf(),
            boot_record: path.with_extension("boot"),
            boot_id: boot_id.to_string(),
            at_boot: Arc::default(),
        }
    }

    /// Whether the offset goes through the BIOS. Doesn't ask the BIOS.
    pub(crate) fn is_available(&self) -> bool {
        self.path.exists()
    }

    /// The offset this boot started with, given the one that is `stored` now.
    /// It has to be asked for before the stored one is changed.
    pub(crate) fn at_boot_mv(&self, stored: i32) -> i32 {
        *self.at_boot.get_or_init(|| {
            let saved = std::fs::read_to_string(&self.boot_record)
                .ok()
                .and_then(|text| serde_json::from_str::<BootRecord>(&text).ok())
                .filter(|record| !self.boot_id.is_empty() && record.boot_id == self.boot_id);
            if let Some(record) = saved {
                return record.core_mv;
            }
            let record = BootRecord {
                boot_id: self.boot_id.clone(),
                core_mv: stored,
            };
            let text = serde_json::to_string(&record).unwrap_or_default();
            if let Err(e) = crate::settings_backup::write_atomic(&self.boot_record, &text) {
                log::warn!(
                    "Undervolt: could not save {}: {e}",
                    self.boot_record.display()
                );
            }
            stored
        })
    }

    /// The offset the BIOS has stored, or `None` if this laptop can't do it or
    /// the driver isn't loaded. An error is neither: the BIOS has an offset, but
    /// did not say which.
    pub(crate) fn read(&self) -> Result<Option<i32>, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => match text.trim().parse() {
                Ok(mv) => Ok(Some(mv)),
                Err(e) => Err(format!("unexpected voltage offset {text:?}: {e}")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("the BIOS did not report its voltage offset: {e}")),
        }
    }

    /// `read`, but a BIOS that doesn't answer is asked a few more times. For
    /// decisions about the crash guard.
    pub(crate) async fn read_retrying(&self) -> Result<Option<i32>, String> {
        for _ in 1..READ_ATTEMPTS {
            if let Ok(stored) = self.read() {
                return Ok(stored);
            }
            tokio::time::sleep(READ_RETRY_DELAY).await;
        }
        self.read()
    }

    /// Store an offset for the next boot. Takes the BIOS over 100 ms, so it runs
    /// off the async threads.
    pub(crate) async fn store(&self, mv: i32) -> Result<(), String> {
        if !(MIN_MV..=0).contains(&mv) {
            return Err(format!("{mv} mV is outside {MIN_MV} to 0 mV"));
        }
        let bios = self.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::write(&bios.path, mv.to_string())
                .map_err(|e| format!("the BIOS refused the voltage offset: {e}"))?;
            match bios.read()? {
                Some(now) if now == mv => Ok(()),
                now => Err(format!(
                    "the BIOS did not keep the voltage offset (wanted {mv}, reads {now:?})"
                )),
            }
        })
        .await
        .map_err(|e| format!("could not store the voltage offset: {e}"))?
    }
}

/// Lowest offset (mV) that may be stored before the next reboot.
///
/// The crash guard can't see a crash before the daemon starts, so each boot may
/// only go `MAX_STEP_MV` below the offset the CPU is known to run with.
/// `start_mv`, stored when this boot started, stands in if that can't be read.
/// An offset that is already stored may be kept, whoever set it.
pub(crate) fn lowest_next_mv(running_mv: Option<f64>, start_mv: i32, stored_mv: i32) -> i32 {
    let running = running_mv.map_or(start_mv, |mv| mv.round() as i32);
    (running - MAX_STEP_MV).min(stored_mv).max(MIN_MV)
}

/// Whether the stored offset is not the one the CPU is running with. `start_mv`
/// stands in for that one if it can't be read, as in `lowest_next_mv`.
pub(crate) fn reboot_pending(running_mv: Option<f64>, start_mv: i32, stored_mv: i32) -> bool {
    match running_mv {
        Some(running) => (running - f64::from(stored_mv)).abs() > 1.0,
        None => start_mv != stored_mv,
    }
}

/// Wait for a kernel module that is still being loaded: its device shows up
/// before its attributes do. `initstate` is the module's file in /sys/module.
pub(crate) async fn wait_until_loaded(initstate: &Path, timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout
        && std::fs::read_to_string(initstate).is_ok_and(|state| state.trim() == "coming")
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_driver_that_is_still_loading_is_waited_for() {
        let path = std::env::temp_dir().join(format!("omen-bios-uv-{}-init", std::process::id()));
        std::fs::write(&path, "coming\n").unwrap();
        let (file, start) = (path.clone(), Instant::now());
        let loading = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            std::fs::write(file, "live\n").unwrap();
        });
        wait_until_loaded(&path, Duration::from_secs(5)).await;
        assert!(start.elapsed() >= Duration::from_millis(100), "too early");
        assert!(start.elapsed() < Duration::from_secs(4), "kept waiting");
        loading.await.unwrap();

        // One that never finishes doesn't keep the daemon from starting.
        std::fs::write(&path, "coming\n").unwrap();
        let start = Instant::now();
        wait_until_loaded(&path, Duration::from_millis(150)).await;
        assert!(start.elapsed() < Duration::from_secs(2));
        let _ = std::fs::remove_file(&path);

        // Built in, or not there at all: nothing to wait for.
        let start = Instant::now();
        wait_until_loaded(&path, Duration::from_secs(5)).await;
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    fn bios_with(name: &str, content: &str) -> (PathBuf, BiosUndervolt) {
        let path = std::env::temp_dir().join(format!("omen-bios-uv-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        (path.clone(), BiosUndervolt::at(&path, ""))
    }

    #[test]
    fn no_driver_attribute_means_unsupported() {
        let bios = BiosUndervolt::at(Path::new("/nonexistent/cpu_core_voltage_offset_mv"), "");
        assert_eq!(bios.read(), Ok(None));
    }

    #[test]
    fn stored_offset_is_read_from_the_driver() {
        let (path, bios) = bios_with("read", "-130\n");
        assert_eq!(bios.read(), Ok(Some(-130)));
        std::fs::write(&path, "garbage\n").unwrap();
        assert!(bios.read().is_err(), "not the same as unsupported");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn storing_an_offset_replaces_the_old_one() {
        let (path, bios) = bios_with("store", "-130\n");
        assert_eq!(bios.store(-125).await, Ok(()));
        assert_eq!(bios.read(), Ok(Some(-125)));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn unsafe_offsets_never_reach_the_bios() {
        let (path, bios) = bios_with("range", "-130\n");
        for mv in [1, 25, MIN_MV - 1, i32::MIN, i32::MAX] {
            assert!(bios.store(mv).await.is_err(), "{mv} mV must be refused");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "-130\n");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn an_offset_the_bios_did_not_keep_is_an_error() {
        // Accepts the write, but reads back nothing.
        let bios = BiosUndervolt::at(Path::new("/dev/null"), "");
        assert!(bios.store(-125).await.is_err());
    }

    #[tokio::test]
    async fn a_slow_bios_does_not_block_the_daemon() {
        // The real BIOS takes over 100 ms. A pipe that nobody reads yet blocks
        // the write the same way.
        let path = std::env::temp_dir().join(format!("omen-bios-uv-{}-slow", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        let pipe = path.clone();
        let slow_bios = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let stored = std::fs::read_to_string(&pipe).unwrap();
            std::fs::write(&pipe, stored).unwrap();
        });

        let bios = BiosUndervolt::at(&path, "");
        let store = bios.store(-125);
        tokio::pin!(store);
        let mut other_work = 0;
        let result = loop {
            tokio::select! {
                result = &mut store => break result,
                _ = tokio::time::sleep(Duration::from_millis(5)) => other_work += 1,
            }
        };
        slow_bios.join().unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(result, Ok(()));
        assert!(other_work > 3, "nothing else ran while the BIOS was busy");
    }

    #[test]
    fn next_offset_is_at_most_one_step_below_the_running_one() {
        assert_eq!(lowest_next_mv(Some(0.0), 0, 0), -50);
        assert_eq!(lowest_next_mv(Some(-100.0), -100, -100), -150);
        // The register counts in 1/1.024 mV: -50 reads back as -49.8.
        assert_eq!(lowest_next_mv(Some(-49.8046875), -50, -50), -100);
        assert_eq!(lowest_next_mv(Some(-180.0), -180, -180), MIN_MV);
    }

    #[test]
    fn storing_steps_without_a_reboot_does_not_lower_the_limit() {
        assert_eq!(lowest_next_mv(Some(0.0), 0, -50), -50);
        // Raising the stored offset doesn't either.
        assert_eq!(lowest_next_mv(Some(-100.0), -100, 0), -150);
    }

    #[test]
    fn an_offset_already_stored_by_another_tool_may_be_kept() {
        assert_eq!(lowest_next_mv(Some(0.0), 0, -137), -137);
    }

    #[test]
    fn the_offset_from_the_start_counts_when_the_cpu_cannot_be_read() {
        assert_eq!(lowest_next_mv(None, -30, -80), -80);
        assert_eq!(lowest_next_mv(None, -30, -30), -80);
    }

    #[test]
    fn reboot_is_pending_until_the_cpu_runs_the_stored_offset() {
        assert!(reboot_pending(Some(-129.8828125), -130, -125));
        assert!(!reboot_pending(Some(-125.0), -125, -125));
        // The register counts in 1/1.024 mV, so -130 reads back as -129.88.
        assert!(!reboot_pending(Some(-129.8828125), -130, -130));
        assert!(reboot_pending(Some(-129.8828125), -130, 0));
        // What the CPU runs with counts, not when the daemon started.
        assert!(reboot_pending(Some(-129.8828125), -125, -125));
        assert!(reboot_pending(None, -130, -125));
        assert!(!reboot_pending(None, -125, -125));
    }
}

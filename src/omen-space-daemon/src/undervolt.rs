use crate::bios_undervolt::BiosUndervolt;
use log::{info, warn};
/// Undervolt service - matches Python intel_undervolt.py feature-for-feature.
///
/// D-Bus interface: com.yyl.hpmanager.undervolt (backward compat) +
///                  org.hp.omen.Undervolt (new canonical name)
///
/// Methods exposed:
///   SetOffset(plane: s, offset_mv: i) -> resp: s
///   GetState()  -> j: s   (offsets per plane + TCC + availability)
///   SetTccOffset(val: i)  -> resp: s
///   ReadOffsets()         -> j: s   (live read from MSR)
///   Ping()                -> resp: s
///
/// Intel MSR 0x150 layout matches intel_undervolt.py exactly:
///   pack_offset(plane, offset) = (1<<63) | (plane<<40) | (1<<36) | (1<<32) | offset_bits
///   offset_bits = 0xFFE00000 & ((x & 0xFFF) << 21)  where x = round(mV * 1.024)
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;
use zbus::interface;

const CONFIG_PATH: &str = "/etc/omen-space/undervolt.json";

// Intel MSR addresses matching intel_undervolt.py ADDRESSES
const MSR_VOLTAGE_OFFSETS: u64 = 0x150;
const MSR_TEMPERATURE: u64 = 0x1a2;

// Voltage plane indices matching Python PLANES dict
const PLANE_CORE: u32 = 0;
const PLANE_GPU: u32 = 1;
const PLANE_CACHE: u32 = 2;
const PLANE_UNCORE: u32 = 3;
const PLANE_ANALOGIO: u32 = 4;

fn plane_index(plane: &str) -> Option<u32> {
    match plane.to_lowercase().as_str() {
        "core" => Some(PLANE_CORE),
        "gpu" => Some(PLANE_GPU),
        "cache" => Some(PLANE_CACHE),
        "uncore" => Some(PLANE_UNCORE),
        "analogio" => Some(PLANE_ANALOGIO),
        _ => None,
    }
}

// ── MSR math — direct port of intel_undervolt.py ──────────────────────────────

/// convert_offset(mV) → offset bits
/// Python: convert_rounded_offset(round(mV * 1.024))
fn convert_offset(mv: i32) -> u64 {
    let rounded = (mv as f64 * 1.024).round() as i32;
    // convert_rounded_offset
    0xFFE00000u64 & (((rounded as u64) & 0xFFF) << 21)
}

/// pack_offset(plane, offset_bits) for write
/// Python: (1<<63) | (plane<<40) | (1<<36) | (1<<32) | offset
fn pack_offset_write(plane: u32, offset_bits: u64) -> u64 {
    (1u64 << 63) | ((plane as u64) << 40) | (1u64 << 36) | (1u64 << 32) | offset_bits
}

/// pack_offset(plane) for read (no offset bits, no write flag)
fn pack_offset_read(plane: u32) -> u64 {
    (1u64 << 63) | ((plane as u64) << 40) | (1u64 << 36)
}

/// unconvert_offset: offset bits → mV (approximate)
fn unconvert_offset(bits: u64) -> f64 {
    let x = (bits >> 21) as i32;
    let rounded = if x <= 1024 { x } else { -(2048 - x) };
    rounded as f64 / 1.024
}

/// The offset in a reply to a read request for `plane`. `None` if the register
/// holds something else: it is busy, reports an error, or another program sent a
/// request of its own in between. Not every CPU repeats the plane in its reply.
fn parse_reply(reply: u64, plane: u32) -> Option<f64> {
    let header = reply >> 32;
    (header == 0 || header == u64::from(plane) << 8).then(|| unpack_offset(reply))
}

/// unpack_offset: from MSR read response → mV
fn unpack_offset(msr_response: u64) -> f64 {
    let plane_index = msr_response >> 40;
    let offset_bits = msr_response ^ (plane_index << 40);
    unconvert_offset(offset_bits)
}

// ── MSR I/O ───────────────────────────────────────────────────────────────────

fn msr_path(cpu: usize) -> String {
    format!("/dev/cpu/{}/msr", cpu)
}

fn count_cpus() -> usize {
    static CPU_COUNT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CPU_COUNT.get_or_init(|| {
        (0..256)
            .filter(|&i| Path::new(&msr_path(i)).exists())
            .count()
            .max(1)
    })
}

fn write_msr(val: u64, addr: u64) -> bool {
    let cpu_count = count_cpus();
    let mut ok = false;
    for cpu in 0..cpu_count {
        let path = msr_path(cpu);
        if let Ok(mut f) = OpenOptions::new().write(true).open(&path) {
            if f.seek(SeekFrom::Start(addr)).is_ok() {
                let bytes = val.to_le_bytes();
                if f.write_all(&bytes).is_ok() {
                    ok = true;
                }
            }
        }
    }
    ok
}

fn read_msr(addr: u64, cpu: usize) -> Option<u64> {
    let path = msr_path(cpu);
    let mut f = File::open(&path).ok()?;
    f.seek(SeekFrom::Start(addr)).ok()?;
    let mut buf = [0u8; 8];
    f.read_exact(&mut buf).ok()?;
    Some(u64::from_le_bytes(buf))
}

/// MSR 0x150 takes a request and is then read for the reply, so requests must
/// not overlap.
static VOLTAGE_REGISTER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_voltage_register() -> std::sync::MutexGuard<'static, ()> {
    VOLTAGE_REGISTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Raw reply to a read request for a plane.
fn read_plane(plane: u32) -> Option<u64> {
    let _guard = lock_voltage_register();
    write_msr(pack_offset_read(plane), MSR_VOLTAGE_OFFSETS)
        .then(|| read_msr(MSR_VOLTAGE_OFFSETS, 0))
        .flatten()
}

fn write_plane_offset(plane: u32, mv: i32) -> bool {
    let _guard = lock_voltage_register();
    write_msr(
        pack_offset_write(plane, convert_offset(mv)),
        MSR_VOLTAGE_OFFSETS,
    )
}

fn ensure_msr_module() {
    if !Path::new("/dev/cpu/0/msr").exists() {
        let _ = std::process::Command::new("modprobe").arg("msr").output();
    }
}

// ── Config ─────────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(crate) struct UndervoltConfig {
    offsets: HashMap<String, i32>,
    tcc_offset: i32,
    pending_confirmation: bool,
    /// The saved core offset is stored in the BIOS, not written to MSR 0x150.
    #[serde(default)]
    core_in_bios: bool,
    /// Set while the BIOS is being given a new core offset: the one it replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    core_replacing: Option<i32>,
}

impl Default for UndervoltConfig {
    fn default() -> Self {
        let mut offsets = HashMap::new();
        for p in ["core", "gpu", "cache", "uncore", "analogio"] {
            offsets.insert(p.to_string(), 0);
        }
        Self {
            offsets,
            tcc_offset: 0,
            pending_confirmation: false,
            core_in_bios: false,
            core_replacing: None,
        }
    }
}

impl UndervoltConfig {
    /// Settings backup: parse an imported `undervolt.json` section. Offsets in a
    /// backup were confirmed on the machine that exported them, so the crash
    /// guard flag is cleared (otherwise the next start would zero them again).
    pub(crate) fn validate_backup_section(
        value: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let mut cfg: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        cfg.pending_confirmation = false;
        cfg.core_replacing = None;
        serde_json::to_value(cfg).map_err(|e| e.to_string())
    }

    /// TuningStartupRecoveryGuard: the flag is set while offsets are applied
    /// and cleared only by a clean shutdown (or an explicit `Confirm`). If it is
    /// still set at startup, the previous session crashed, froze or lost power
    /// with offsets applied: zero them. Returns the planes that were non-zero,
    /// or `None` if there was nothing to recover.
    fn recover_after_unclean_shutdown(&mut self) -> Option<Vec<String>> {
        if !self.pending_confirmation {
            return None;
        }
        let mut was_set: Vec<String> = self
            .offsets
            .iter()
            .filter(|(_, &mv)| mv != 0)
            .map(|(p, _)| p.clone())
            .collect();
        was_set.sort();
        for mv in self.offsets.values_mut() {
            *mv = 0;
        }
        self.pending_confirmation = false;
        self.core_in_bios = false;
        self.core_replacing = None;
        Some(was_set)
    }

    /// Save an offset that was just set. Returns the one it replaces.
    fn set(&mut self, plane: &str, mv: i32, in_bios: bool) -> i32 {
        if plane == "core" {
            self.core_in_bios = in_bios && mv != 0;
            self.core_replacing = None;
        }
        self.arm();
        self.offsets.insert(plane.to_string(), mv).unwrap_or(0)
    }

    /// Put a core offset on record before the BIOS gets it, in place of
    /// `stored`. Until `set` records the outcome, the BIOS may have either one,
    /// so the crash guard covers both.
    fn begin_bios_change(&mut self, mv: i32, stored: i32) {
        let replacing = self.owns_bios_offset(stored).then_some(stored);
        self.set("core", mv, true);
        self.core_in_bios = true;
        self.core_replacing = replacing;
    }

    /// Whether an offset found in the BIOS was set here, rather than in Omen
    /// Gaming Hub or another tool.
    fn owns_bios_offset(&self, stored: i32) -> bool {
        stored != 0
            && (self.offsets.get("core") == Some(&stored) || self.core_replacing == Some(stored))
    }

    /// Offsets are applied for this session.
    fn arm(&mut self) {
        self.pending_confirmation = true;
    }

    /// Clean shutdown. Returns true if the flag was set (config needs saving).
    fn disarm_on_clean_shutdown(&mut self) -> bool {
        std::mem::replace(&mut self.pending_confirmation, false)
    }

    fn load_from(path: &Path) -> Self {
        if let Ok(data) = std::fs::read_to_string(path) {
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            Self::default()
        }
    }
    fn save_to(&self, path: &Path) {
        if let Err(e) = self.try_save_to(path) {
            warn!("Undervolt: could not save {}: {e}", path.display());
        }
    }

    /// Returns once the file is on the disk: the crash guard needs it after a
    /// crash that may be seconds away.
    fn try_save_to(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        crate::settings_backup::write_atomic_with_mode(path, &json, Some(0o644))?;
        match path.parent() {
            Some(dir) => File::open(dir)?.sync_all(),
            None => Ok(()),
        }
    }
}

// ── Service ───────────────────────────────────────────────────────────────────

/// How long `GetState` goes without asking the BIOS and the CPU again.
const BIOS_VIEW_TTL: std::time::Duration = std::time::Duration::from_secs(1);

/// The core offset as last read for `GetState`.
#[derive(Clone)]
struct BiosView {
    read_at: std::time::Instant,
    /// What the BIOS has stored; `None` if offsets don't go through it.
    stored: Result<Option<i32>, String>,
    /// What the CPU is running with, if that can be read.
    running_mv: Option<f64>,
}

#[derive(Clone)]
pub struct UndervoltService {
    config: Arc<Mutex<UndervoltConfig>>,
    config_path: PathBuf,
    /// Core offset kept by the HP BIOS, on laptops that lock MSR 0x150.
    bios: BiosUndervolt,
    bios_view: Arc<Mutex<Option<BiosView>>>,
    /// A crash with an offset in the BIOS that this session can't reset: the
    /// driver for it isn't loaded (another kernel, for example), or the BIOS
    /// refused. It stays on record for a session that can.
    crash_on_record: Arc<std::sync::atomic::AtomicBool>,
    available: bool,
    is_amd: bool,
    voltage_locked: bool,
    /// Large offsets being tried out (Security step 4).
    trial: Arc<Mutex<Option<Trial>>>,
    /// A write was ignored by the CPU (readback mismatch): locked by BIOS.
    bios_locked: Arc<std::sync::atomic::AtomicBool>,
}

// ── Trial window for large offsets (Security tab, step 4) ────────────────────

/// Seconds a large offset is kept before it is reverted, unless `Confirm`ed.
pub const TRIAL_SECS: u64 = 60;
/// Intel: offsets below this (mV) are tried first.
pub const TRIAL_THRESHOLD_INTEL_MV: i32 = -50;
/// AMD Curve Optimizer: counts below this are tried first.
pub const TRIAL_THRESHOLD_AMD: i32 = -15;

#[derive(Debug, Clone)]
pub(crate) struct Trial {
    id: u64,
    deadline: std::time::Instant,
    /// (plane, value to go back to), in the order they joined the trial.
    revert: Vec<(String, i32)>,
}

/// A new offset needs the trial window when it is large and goes further
/// than the value it replaces (making it smaller never needs one).
pub(crate) fn needs_trial(is_amd: bool, previous: i32, new: i32) -> bool {
    let threshold = if is_amd {
        TRIAL_THRESHOLD_AMD
    } else {
        TRIAL_THRESHOLD_INTEL_MV
    };
    new < threshold && new < previous
}

/// Add a plane to the running trial (or start one), keeping the first
/// value to go back to. Returns the new trial id.
pub(crate) fn join_trial(
    trial: &mut Option<Trial>,
    plane: &str,
    previous: i32,
    next_id: u64,
) -> u64 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(TRIAL_SECS);
    let t = trial.get_or_insert_with(|| Trial {
        id: next_id,
        deadline,
        revert: Vec::new(),
    });
    if !t.revert.iter().any(|(p, _)| p == plane) {
        t.revert.push((plane.to_string(), previous));
    }
    t.id = next_id;
    t.deadline = deadline;
    next_id
}

/// A plane on trial was set again. If the new value wouldn't need a trial
/// compared with the value the trial goes back to (e.g. "Revert now" or a
/// smaller offset), it leaves the trial; the trial ends when none are left.
pub(crate) fn leave_trial(trial: &mut Option<Trial>, is_amd: bool, plane: &str, new: i32) {
    let Some(t) = trial.as_mut() else { return };
    t.revert
        .retain(|(p, back_to)| p != plane || needs_trial(is_amd, *back_to, new));
    if t.revert.is_empty() {
        *trial = None;
    }
}

static TRIAL_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Why voltage offsets can't be changed, if they can't.
pub(crate) fn lock_reason(
    available: bool,
    voltage_locked: bool,
    lockdown: Option<&str>,
    bios_locked: bool,
) -> Option<&'static str> {
    if !available {
        Some("unavailable")
    } else if voltage_locked {
        Some("cpu_model")
    } else if lockdown.is_some_and(|m| m != "none") {
        Some("kernel_lockdown")
    } else if bios_locked {
        Some("bios")
    } else {
        None
    }
}

pub(crate) fn kernel_lockdown_mode() -> Option<String> {
    std::fs::read_to_string("/sys/kernel/security/lockdown")
        .ok()
        .and_then(|r| crate::security::parse_lockdown(&r))
}

pub(crate) fn is_cpu_voltage_locked(cpu_spec: &str) -> bool {
    let cpu_upper = cpu_spec.to_uppercase();
    if cpu_upper.contains("AMD") {
        return false;
    }
    // Intel Core Ultra (Meteor Lake / Arrow Lake / Lunar Lake, including HX SKUs)
    // does not support legacy FIVR MSR 0x150 voltage offsets (#338).
    if cpu_upper.contains("CORE ULTRA") || cpu_upper.contains("ULTRA ") {
        return true;
    }
    let is_unlocked_hx =
        cpu_upper.contains("HX") || cpu_upper.contains("HK") || cpu_upper.contains("-K ");
    let is_locked_gen = cpu_upper.contains("12TH GEN")
        || cpu_upper.contains("13TH GEN")
        || cpu_upper.contains("14TH GEN")
        || cpu_upper.contains("I5-12")
        || cpu_upper.contains("I7-12")
        || cpu_upper.contains("I9-12")
        || cpu_upper.contains("I5-13")
        || cpu_upper.contains("I7-13")
        || cpu_upper.contains("I9-13")
        || cpu_upper.contains("I5-14")
        || cpu_upper.contains("I7-14")
        || cpu_upper.contains("I9-14");
    is_locked_gen && !is_unlocked_hx
}

const INTEL_TCC_SYSFS_PATH: &str = "/sys/bus/pci/devices/0000:00:04.0/tcc_offset_degree_celsius";

/// Read `(tj_max, hw_tcc_offset, tcc_locked)` from Intel MSR 0x1a2 (`MSR_IA32_TEMPERATURE_TARGET`)
/// and/or the kernel's `processor_thermal_device_pci` sysfs node.
/// MSR 0x1a2 layout on modern Intel:
///   - Bit 31: Locked (1 = locked by BIOS/firmware until reset)
///   - Bits 29:24: TCC Activation Offset (6-bit unsigned degree offset)
///   - Bits 23:16: Temperature Target / TjMax (8-bit °C, e.g. 100 or 105)
fn read_intel_tcc_hw() -> (i32, Option<i32>, bool) {
    let mut tj_max = 100;
    let mut hw_offset = None;
    let mut locked = false;

    if let Some(raw) = read_msr(MSR_TEMPERATURE, 0) {
        locked = ((raw >> 31) & 1) != 0;
        let tj = ((raw >> 16) & 0xFF) as i32;
        if (70..=130).contains(&tj) {
            tj_max = tj;
        }
        let off = ((raw >> 24) & 0x3F) as i32;
        hw_offset = Some(off);
    }

    if let Ok(s) = std::fs::read_to_string(INTEL_TCC_SYSFS_PATH) {
        if let Ok(sysfs_off) = s.trim().parse::<i32>() {
            if sysfs_off >= 0 {
                hw_offset = Some(sysfs_off);
            }
        }
    }

    (tj_max, hw_offset, locked)
}

fn has_ryzenadj() -> bool {
    const COMMON_PATHS: &[&str] = &[
        "/usr/bin/ryzenadj",
        "/usr/local/bin/ryzenadj",
        "/bin/ryzenadj",
        "/usr/sbin/ryzenadj",
        "/usr/local/sbin/ryzenadj",
    ];

    if COMMON_PATHS.iter().any(|path| Path::new(path).is_file()) {
        return true;
    }

    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join("ryzenadj"))
                .any(|path| path.is_file())
        })
        .unwrap_or(false)
}

impl UndervoltService {
    pub async fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let specs = crate::sysmon::get_hardware_specs();
        let is_amd = specs.cpu_spec.to_uppercase().contains("AMD");
        let voltage_locked = is_cpu_voltage_locked(&specs.cpu_spec);
        ensure_msr_module();

        let available = if is_amd {
            has_ryzenadj()
        } else {
            Path::new("/dev/cpu/0/msr").exists() || Path::new(INTEL_TCC_SYSFS_PATH).exists()
        };

        let svc = Self::with_paths(
            PathBuf::from(CONFIG_PATH),
            BiosUndervolt::system(),
            available,
            is_amd,
            voltage_locked,
        );
        svc.start().await;
        Ok(svc)
    }

    fn with_paths(
        config_path: PathBuf,
        bios: BiosUndervolt,
        available: bool,
        is_amd: bool,
        voltage_locked: bool,
    ) -> Self {
        Self {
            config: Arc::new(Mutex::new(UndervoltConfig::load_from(&config_path))),
            config_path,
            crash_on_record: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            bios,
            bios_view: Arc::default(),
            available,
            is_amd,
            voltage_locked,
            trial: Arc::new(Mutex::new(None)),
            bios_locked: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Recover from a crashed session, or re-apply the saved settings.
    async fn start(&self) {
        // Read once, so that every decision below is about the same offset.
        let bios_mv = match self.bios.read_retrying().await {
            Ok(None) if self.config.lock().await.core_in_bios => {
                warn!("Undervolt: the core offset is in the BIOS, but the hp-wmi driver for it isn't loaded. A crash can't reset it until it is.");
                self.guard_from_afar().await;
                None
            }
            Ok(Some(mv)) => {
                self.bios.at_boot_mv(mv);
                self.check_startup_recovery(Some(mv)).await;
                Some(mv)
            }
            Ok(None) => {
                if self.available {
                    self.check_startup_recovery(None).await;
                }
                None
            }
            Err(e) => {
                warn!("Undervolt: {e}. A crash can't reset it in this session.");
                self.guard_from_afar().await;
                None
            }
        };
        if self.available || bios_mv.is_some() {
            let applied = self.apply_all_offsets().await;
            let mut cfg = self.config.lock().await;
            let ours = bios_mv.filter(|&mv| cfg.owns_bios_offset(mv));
            if applied > 0 || ours.is_some() {
                // Re-arm the crash guard for this session: the offsets are kept
                // only if it ends with a clean shutdown (`mark_clean_shutdown`).
                match ours {
                    Some(mv) => {
                        cfg.set("core", mv, true);
                    }
                    None => {
                        cfg.core_in_bios = false;
                        cfg.arm();
                    }
                }
                cfg.save_to(&self.config_path);
            }
            drop(cfg);
            self.restore_saved_tcc_offset().await;
        } else if self.is_amd {
            warn!("Undervolt: ryzenadj is not installed. AMD tuning unavailable.");
        } else {
            warn!("Undervolt: /dev/cpu/0/msr not available (is msr module loaded?)");
        }
    }

    /// Waking from suspend resets the voltage offsets (MSR 0x150) and the TCC
    /// offset (MSR 0x1a2), like a boot does. Re-apply the saved values. The
    /// crash guard stays armed from startup, so nothing else changes.
    pub async fn reapply_after_resume(&self) {
        if !self.available {
            return;
        }
        let applied = self.apply_all_offsets().await;
        if applied > 0 {
            info!(
                "Undervolt: re-applied {} voltage offset(s) after wake",
                applied
            );
        }
        self.restore_saved_tcc_offset().await;
    }

    /// The BIOS applies its offset in this session too, but it can't be reset
    /// from here. Put a crash on record for a session that can.
    async fn guard_from_afar(&self) {
        let mut cfg = self.config.lock().await;
        if cfg.pending_confirmation {
            self.set_crash_on_record(true);
        } else if cfg.core_in_bios {
            cfg.arm();
            cfg.save_to(&self.config_path);
        }
    }

    fn crash_on_record(&self) -> bool {
        self.crash_on_record
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn set_crash_on_record(&self, value: bool) {
        self.crash_on_record
            .store(value, std::sync::atomic::Ordering::Relaxed);
    }

    /// Re-apply the saved voltage offsets. Returns how many non-zero offsets
    /// were applied.
    async fn apply_all_offsets(&self) -> usize {
        let cfg = self.config.lock().await.clone();
        if cfg.core_in_bios || self.bios.is_available() {
            // The BIOS applied its own offset and locked MSR 0x150.
            return 0;
        }
        if self.voltage_locked {
            info!("Undervolt: CPU voltage control is hardware-locked on this SKU; skipping MSR 0x150 startup restore (#313).");
            return 0;
        }
        let mut applied = 0;
        for (plane, &mv) in &cfg.offsets {
            if mv == 0 {
                continue;
            }
            if self.is_amd {
                if plane == "core" {
                    let count = mv.clamp(-30, 30);
                    let _ = std::process::Command::new("ryzenadj")
                        .arg(format!("--set-coall={}", count))
                        .output();
                    info!("Undervolt: AMD Curve Optimizer restored to {}", count);
                    applied += 1;
                }
            } else {
                if let Some(idx) = plane_index(plane) {
                    if write_plane_offset(idx, mv) {
                        info!("Undervolt: restored {} = {}mV", plane, mv);
                        applied += 1;
                    } else {
                        warn!("Undervolt: failed to restore {} = {}mV", plane, mv);
                    }
                }
            }
        }
        applied
    }

    /// The TCC offset lives in MSR 0x1a2, which firmware resets on every boot, so a saved
    /// offset was silently lost after a reboot while the config still showed it. Re-apply it
    /// at startup. Only a non-zero saved value is restored: 0 is also the "never set" default,
    /// and writing it could lower a firmware-provided offset.
    async fn restore_saved_tcc_offset(&self) {
        let saved = self.config.lock().await.tcc_offset;
        if !Self::should_restore_tcc(
            saved,
            if self.is_amd {
                None
            } else {
                read_intel_tcc_hw().1
            },
        ) {
            return;
        }
        let result = self.set_tcc_offset_inner(saved).await;
        if result == "OK" {
            info!("Undervolt: restored saved TCC offset {}°C", saved);
        } else {
            warn!(
                "Undervolt: could not restore saved TCC offset {}°C: {}",
                saved, result
            );
        }
    }

    pub(crate) fn should_restore_tcc(saved: i32, hw_offset: Option<i32>) -> bool {
        saved > 0 && hw_offset != Some(saved)
    }

    /// `bios_mv` is what the BIOS has stored, if it manages the core offset.
    async fn check_startup_recovery(&self, bios_mv: Option<i32>) {
        let mut cfg = self.config.lock().await;
        if !cfg.pending_confirmation {
            return;
        }
        warn!(
            "Undervolt: the last session with voltage offsets did not end with a clean shutdown (crash, freeze or power loss)."
        );
        warn!("Undervolt: TuningStartupRecoveryGuard triggered. Resetting all offsets to 0.");
        if bios_mv.is_some_and(|mv| cfg.owns_bios_offset(mv)) {
            // The BIOS keeps its offset through a crash and applies it on every
            // boot, so it has to be cleared there. Until it is, the crash stays
            // on record for the next start.
            if let Err(e) = self.bios.store(0).await {
                warn!("Undervolt: could not reset the BIOS core offset, trying again at the next start: {e}");
                self.set_crash_on_record(true);
                return;
            }
            warn!("Undervolt: BIOS core offset reset to 0 mV; reboot to apply.");
        }
        let was_set = cfg.recover_after_unclean_shutdown().unwrap_or_default();
        cfg.save_to(&self.config_path);
        drop(cfg);
        if bios_mv.is_some() {
            return;
        }
        // A full crash or power loss resets the CPU anyway, but if only the
        // daemon died the old offsets are still applied in hardware: write 0
        // explicitly so the CPU matches the reset config.
        if self.voltage_locked {
            return;
        }
        for plane in was_set {
            if self.is_amd {
                if plane == "core" {
                    let _ = std::process::Command::new("ryzenadj")
                        .arg("--set-coall=0")
                        .output();
                }
            } else if let Some(idx) = plane_index(&plane) {
                if write_plane_offset(idx, 0) {
                    info!("Undervolt: reset {} to 0mV in hardware", plane);
                } else {
                    warn!("Undervolt: could not reset {} to 0mV in hardware", plane);
                }
            }
        }
    }

    /// Clean daemon shutdown (normal reboot / power-off / service stop): the
    /// offsets survived the session, so they are kept for the next boot.
    /// A crash, freeze or power loss never gets here, so the flag stays set and
    /// the next start resets the offsets (`check_startup_recovery`).
    pub async fn mark_clean_shutdown(&self) {
        // An offset still on trial was never confirmed: don't carry it over.
        if let Some(t) = self.trial.lock().await.take() {
            self.revert_planes(&t.revert, "reverted (not confirmed before shutdown)")
                .await;
        }
        if self.crash_on_record() {
            return;
        }
        let mut cfg = self.config.lock().await;
        if cfg.disarm_on_clean_shutdown() {
            cfg.save_to(&self.config_path);
            info!("Undervolt: clean shutdown; keeping voltage offsets for the next boot.");
        }
    }

    fn detect_external_controller(&self) -> Option<String> {
        let procs = ["intel-undervolt", "throttled", "thermald"];
        for p in procs {
            if let Ok(output) = std::process::Command::new("pgrep")
                .arg("-x")
                .arg(p)
                .output()
            {
                if output.status.success() {
                    return Some(
                        if p == "thermald" {
                            "thermald (may override TCC)"
                        } else {
                            p
                        }
                        .to_string(),
                    );
                }
            }
        }
        None
    }

    fn resolve_bounds(
        &self,
        tj_max: i32,
        current_core: Option<i32>,
        current_cache: Option<i32>,
        current_tcc: Option<i32>,
    ) -> crate::tuning_limits::UndervoltBounds {
        let specs = crate::sysmon::get_hardware_specs();
        let caps =
            crate::capabilities::detect(&specs.board_name, &specs.product_name, &specs.cpu_spec);
        let kernel_tcc_max = if self.is_amd {
            None
        } else {
            crate::tuning_limits::read_intel_tcc_cooling_max()
        };
        crate::tuning_limits::resolve_undervolt_limits(
            &caps,
            &specs.cpu_spec,
            self.is_amd,
            tj_max,
            kernel_tcc_max,
            current_core,
            current_cache,
            current_tcc,
        )
    }

    /// Core offset the CPU is running with (MSR 0x150; readable when locked).
    fn live_core_mv(&self) -> Option<f64> {
        if self.is_amd || !self.available {
            return None;
        }
        read_plane(PLANE_CORE).and_then(|reply| parse_reply(reply, PLANE_CORE))
    }

    /// Lowest core offset the BIOS, which has `stored`, may be given before the
    /// next reboot.
    fn lowest_next_bios_mv(&self, running_mv: Option<f64>, stored: i32) -> i32 {
        let at_boot = self.bios.at_boot_mv(stored);
        crate::bios_undervolt::lowest_next_mv(running_mv, at_boot, stored)
    }

    /// For `GetState`, which anyone on the bus may call: however often that is,
    /// the BIOS is asked at most once per `BIOS_VIEW_TTL`, and it doesn't hold
    /// up the async threads.
    async fn bios_view(&self) -> BiosView {
        let mut cached = self.bios_view.lock().await;
        if let Some(view) = cached.as_ref() {
            if view.read_at.elapsed() < BIOS_VIEW_TTL {
                return view.clone();
            }
        }
        let svc = self.clone();
        let view = tokio::task::spawn_blocking(move || {
            let stored = svc.bios.read();
            let running_mv = match stored {
                Ok(Some(_)) => svc.live_core_mv(),
                _ => None,
            };
            BiosView {
                read_at: std::time::Instant::now(),
                stored,
                running_mv,
            }
        })
        .await
        .unwrap_or_else(|e| BiosView {
            read_at: std::time::Instant::now(),
            stored: Err(e.to_string()),
            running_mv: None,
        });
        *cached = Some(view.clone());
        view
    }

    fn live_tj_max(&self) -> (i32, Option<i32>, bool) {
        if self.is_amd {
            let specs = crate::sysmon::get_hardware_specs();
            (
                crate::tuning_limits::read_amd_tj_max_c(&specs.cpu_spec),
                None,
                false,
            )
        } else {
            read_intel_tcc_hw()
        }
    }
}

// ── D-Bus interface ────────────────────────────────────────────────────────────

#[interface(name = "org.hp.omen.Undervolt")]
impl UndervoltService {
    /// SetOffset(plane, offset_mv) — write voltage offset to Intel MSR 0x150.
    /// Mirrors Python intel_undervolt.set_offset().
    async fn set_offset(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        plane: String,
        offset_mv: i32,
    ) -> zbus::fdo::Result<String> {
        crate::authz::require(
            conn,
            &hdr,
            crate::authz::Level::Sensitive,
            "change CPU voltage offsets",
            "SetOffset",
            &format!("plane={plane:?} offset_mv={offset_mv:?}"),
        )
        .await?;
        Ok(self.set_offset_inner(plane, offset_mv).await)
    }

    /// SetTccOffset(val) — write Intel TCC (thermal throttle) offset to native sysfs or MSR 0x1a2,
    /// or AMD RyzenAdj `--tctl-temp` relative to detected TjMax.
    async fn set_tcc_offset(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        val: i32,
    ) -> zbus::fdo::Result<String> {
        crate::authz::require(
            conn,
            &hdr,
            crate::authz::Level::Sensitive,
            "change the CPU temperature limit",
            "SetTccOffset",
            &format!("val={val:?}"),
        )
        .await?;
        Ok(self.set_tcc_offset_inner(val).await)
    }

    /// GetState — returns persisted offsets and live MSR reads if available.
    async fn get_state(&self) -> String {
        let cfg = self.config.lock().await.clone();
        let external = self.detect_external_controller();
        let mut warning = None;
        if let Some(ref ext) = external {
            warning = Some(format!(
                "External controller detected: {}. This may conflict with Omen Space.",
                ext
            ));
        }
        if self.is_amd && !self.available {
            warning = Some("RyzenAdj is not installed. Please install ryzenadj to use AMD Undervolting & Power Limits.".to_string());
        }

        let (tj_max, hw_tcc_offset, tcc_locked) = self.live_tj_max();
        let trial_remaining = self.trial.lock().await.as_ref().map(|t| {
            t.deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_secs()
        });
        let effective_tcc = hw_tcc_offset.unwrap_or(cfg.tcc_offset);
        let mut reboot_pending = false;
        let mut lowest_next_mv = None;
        let bios = self.bios_view().await;
        let bios_mv = match bios.stored {
            Ok(Some(mv)) => {
                let at_boot = self.bios.at_boot_mv(mv);
                reboot_pending =
                    crate::bios_undervolt::reboot_pending(bios.running_mv, at_boot, mv);
                lowest_next_mv = Some(self.lowest_next_bios_mv(bios.running_mv, mv));
                Some(mv)
            }
            Ok(None) => None,
            Err(e) => {
                warning = Some(format!("Showing the saved core offset: {e}"));
                Some(cfg.offsets.get("core").copied().unwrap_or(0))
            }
        };
        let mut offsets = cfg.offsets;
        if let Some(mv) = bios_mv {
            // The BIOS is what counts, and it only has a core offset.
            offsets.values_mut().for_each(|v| *v = 0);
            offsets.insert("core".to_string(), mv);
        }
        let mut bounds = self.resolve_bounds(
            tj_max,
            offsets.get("core").copied(),
            offsets.get("cache").copied(),
            Some(effective_tcc),
        );
        if bios_mv.is_some() {
            bounds.core_min = bounds.core_min.max(crate::bios_undervolt::MIN_MV);
        }
        let backend = match (bios_mv, self.is_amd) {
            (Some(_), _) => "bios",
            (None, true) => "ryzenadj",
            (None, false) => "msr",
        };
        let voltage_locked = self.voltage_locked && bios_mv.is_none();

        let json = serde_json::json!({
            "available": self.available || bios_mv.is_some(),
            "backend": backend,
            "reboot_pending": reboot_pending,
            "core_min_before_reboot": lowest_next_mv,
            "is_amd": self.is_amd,
            "voltage_locked": voltage_locked,
            "offsets": offsets,
            "core_min": bounds.core_min,
            "core_max": bounds.core_max,
            "core_step": bounds.core_step,
            "cache_min": bounds.cache_min,
            "cache_max": bounds.cache_max,
            "cache_step": bounds.cache_step,
            "co_supported": bounds.co_supported,
            "tcc_offset": effective_tcc,
            "saved_tcc_offset": cfg.tcc_offset,
            "hw_tcc_offset": hw_tcc_offset,
            "tcc_locked": tcc_locked,
            "tcc_min": bounds.tcc_min,
            "tcc_max": bounds.tcc_max,
            "tj_max": bounds.tj_max,
            "limits_source": bounds.source,
            "external_controller": external,
            "warning": warning,
            "trial_remaining_s": trial_remaining,
            "trial_secs": TRIAL_SECS,
            "lock_reason": if bios_mv.is_some() {
                None
            } else {
                lock_reason(
                    self.available,
                    self.voltage_locked,
                    kernel_lockdown_mode().as_deref(),
                    self.bios_locked.load(std::sync::atomic::Ordering::Relaxed),
                )
            },
        });
        json.to_string()
    }

    /// ReadOffsets — live read of all plane offsets from MSR 0x150.
    async fn read_offsets(&self) -> String {
        if !self.available {
            return serde_json::json!({ "error": "MSR/Ryzenadj not available" }).to_string();
        }
        let mut result = serde_json::Map::new();
        if self.is_amd {
            let cfg = self.config.lock().await.clone();
            for (plane, &val) in &cfg.offsets {
                result.insert(plane.to_string(), (val as f64).into());
            }
            let (tj_max, _, _) = self.live_tj_max();
            result.insert(
                "tcc_target_c".into(),
                ((tj_max - cfg.tcc_offset).max(0) as u64).into(),
            );
        } else {
            if !self.voltage_locked {
                for (plane, idx) in &[
                    ("core", PLANE_CORE),
                    ("gpu", PLANE_GPU),
                    ("cache", PLANE_CACHE),
                    ("uncore", PLANE_UNCORE),
                ] {
                    if let Some(mv) = read_plane(*idx).and_then(|reply| parse_reply(reply, *idx)) {
                        result.insert(plane.to_string(), mv.into());
                    }
                }
            }
            let (tj_max, hw_off, locked) = read_intel_tcc_hw();
            let off = hw_off.unwrap_or(0);
            result.insert("tj_max_c".into(), (tj_max as i64).into());
            result.insert("tcc_offset_c".into(), (off as i64).into());
            result.insert("tcc_locked".into(), locked.into());
            result.insert("tcc_target_c".into(), ((tj_max - off).max(0) as u64).into());
        }
        serde_json::Value::Object(result).to_string()
    }

    async fn ping(&self) -> String {
        "OK".to_string()
    }

    /// Keep voltage offsets that are on trial (they are reverted after
    /// `TRIAL_SECS` otherwise).
    async fn confirm(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        crate::authz::require(
            conn,
            &hdr,
            crate::authz::Level::Sensitive,
            "confirm voltage offsets",
            "Confirm",
            "",
        )
        .await?;
        Ok(self.confirm_inner().await)
    }
}

/// Bodies of the D-Bus methods above that check authorization (Security
/// step 2). The D-Bus methods call these after `authz::require`; daemon-
/// internal callers and tests call them directly.
impl UndervoltService {
    pub(crate) async fn set_offset_inner(&self, plane: String, offset_mv: i32) -> String {
        let Some(idx) = plane_index(&plane) else {
            warn!("SetOffset: unknown plane '{}'", plane);
            return "FAIL".to_string();
        };

        if self.bios.is_available() {
            let result = self.set_bios_offset(&plane, offset_mv).await;
            *self.bios_view.lock().await = None;
            return result;
        }
        if self.config.lock().await.core_in_bios {
            // The register is locked. It accepts nothing, but the offset it
            // already has would read back as if it did.
            warn!("SetOffset: rejected: the core offset is in the BIOS, and the hp-wmi driver for it isn't loaded");
            return "FAIL: the driver that can change the offset in the BIOS isn't loaded"
                .to_string();
        }

        if !self.available {
            warn!("SetOffset: MSR or ryzenadj not available");
            return "FAIL".to_string();
        }

        let (tj_max, _, _) = self.live_tj_max();
        let bounds = self.resolve_bounds(tj_max, None, None, None);
        if self.is_amd && !bounds.co_supported {
            warn!("SetOffset: Curve Optimizer is not supported on this AMD processor");
            return "FAIL: Curve Optimizer is not supported on this AMD processor".to_string();
        }
        let (min_v, max_v) = if plane.eq_ignore_ascii_case("core") {
            (bounds.core_min, bounds.core_max)
        } else {
            (bounds.cache_min, bounds.cache_max)
        };
        let mv = offset_mv.clamp(min_v, max_v);

        if self.voltage_locked {
            if mv == 0 {
                return "OK".to_string();
            }
            warn!("SetOffset: rejected plane='{}' val={}mV — CPU voltage offsets are hardware-locked on this processor (#313)", plane, mv);
            return "FAIL: CPU voltage offset is locked by hardware on this processor".to_string();
        }

        // Avoid touching MSR 0x150 when asked to set 0 mV and the saved offset for this plane is already 0 (#313).
        if mv == 0 {
            let prev = self
                .config
                .lock()
                .await
                .offsets
                .get(&plane.to_lowercase())
                .copied()
                .unwrap_or(0);
            if prev == 0 {
                return "OK".to_string();
            }
        }

        if let Err(e) = self.write_plane(&plane, idx, mv) {
            return e;
        }

        // Persist with pending confirmation (TuningStartupRecoveryGuard)
        let previous = {
            let mut cfg = self.config.lock().await;
            let previous = cfg.set(&plane.to_lowercase(), mv, false);
            cfg.save_to(&self.config_path);
            previous
        };
        if needs_trial(self.is_amd, previous, mv) {
            self.start_trial(&plane.to_lowercase(), previous).await;
        } else {
            leave_trial(
                &mut *self.trial.lock().await,
                self.is_amd,
                &plane.to_lowercase(),
                mv,
            );
        }

        info!("SetOffset: plane='{}' val={}", plane, mv);
        "OK".to_string()
    }

    pub(crate) async fn set_tcc_offset_inner(&self, val: i32) -> String {
        if !self.available {
            return "FAIL: TCC offset interface unavailable".to_string();
        }

        let (tj_max, hw_off, locked) = self.live_tj_max();
        let bounds = self.resolve_bounds(tj_max, None, None, hw_off);
        let val = val.clamp(bounds.tcc_min, bounds.tcc_max);

        if self.is_amd {
            let max_temp = (bounds.tj_max - val).max(65);
            let ok = std::process::Command::new("ryzenadj")
                .arg(format!("--tctl-temp={}", max_temp))
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !ok {
                return "FAIL: ryzenadj failed to set tctl-temp".to_string();
            }
        } else {
            if locked {
                if hw_off == Some(val) {
                    return "OK".to_string();
                }
                warn!(
                    "SetTccOffset({}): MSR 0x1a2 bit 31 is locked by firmware (current hardware offset: {:?}°C)",
                    val, hw_off
                );
                return format!(
                    "FAIL: TCC offset is locked by firmware at {}°C",
                    hw_off.unwrap_or(0)
                );
            }

            // 1. Prefer the kernel's native processor_thermal_device_pci sysfs attribute when available (#313).
            //    If the native sysfs attribute exists and rejects the write, fail cleanly instead of falling
            //    back to raw MSR 0x1a2 writes that may have a different register layout (#338).
            if Path::new(INTEL_TCC_SYSFS_PATH).exists() {
                if std::fs::write(INTEL_TCC_SYSFS_PATH, format!("{}\n", val)).is_ok() {
                    let (_, new_hw, _) = read_intel_tcc_hw();
                    if new_hw == Some(val) {
                        {
                            let mut cfg = self.config.lock().await;
                            cfg.tcc_offset = val;
                            cfg.save_to(&self.config_path);
                        }
                        info!("SetTccOffset (sysfs): {}", val);
                        return "OK".to_string();
                    }
                }
                warn!(
                    "SetTccOffset({}): native sysfs {} rejected write or readback mismatch",
                    val, INTEL_TCC_SYSFS_PATH
                );
                return "FAIL: Native sysfs TCC offset write rejected".to_string();
            }

            // 2. Fallback to MSR 0x1a2 read-modify-write (bits 29:24, preserving TjMax in bits 23:16) with readback verification
            {
                let mut write_ok = true;
                let cpu_count = count_cpus();
                for cpu in 0..cpu_count {
                    let path = msr_path(cpu);
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                    {
                        use std::io::{Read, Seek, SeekFrom, Write};
                        if f.seek(SeekFrom::Start(MSR_TEMPERATURE)).is_ok() {
                            let mut bytes = [0u8; 8];
                            if f.read_exact(&mut bytes).is_ok() {
                                let cur_val = u64::from_le_bytes(bytes);
                                // Clear bits 29:24 (mask 0x3F000000), then set them to the new offset
                                let new_val =
                                    (cur_val & !0x3F000000u64) | ((val as u64 & 0x3F) << 24);
                                if f.seek(SeekFrom::Start(MSR_TEMPERATURE)).is_ok() {
                                    if f.write_all(&new_val.to_le_bytes()).is_err() {
                                        warn!(
                                            "SetTccOffset: MSR 0x1a2 write failed on CPU {}",
                                            cpu
                                        );
                                        write_ok = false;
                                    }
                                } else {
                                    write_ok = false;
                                }
                            } else {
                                write_ok = false;
                            }
                        } else {
                            write_ok = false;
                        }
                    } else {
                        write_ok = false;
                    }
                }
                let (_, verify_off, _) = read_intel_tcc_hw();
                if !write_ok || verify_off != Some(val) {
                    warn!(
                        "SetTccOffset({}): write or readback verification failed (readback={:?})",
                        val, verify_off
                    );
                    return "FAIL: Failed to apply or verify TCC offset in hardware".to_string();
                }
            }
        }

        {
            let mut cfg = self.config.lock().await;
            cfg.tcc_offset = val;
            cfg.save_to(&self.config_path);
        }
        info!("SetTccOffset: {}", val);
        "OK".to_string()
    }

    /// Keep offsets that are on trial (step 4). The crash guard (#485) stays
    /// armed: offsets are still reset if this session ends uncleanly.
    pub(crate) async fn confirm_inner(&self) -> String {
        if self.trial.lock().await.take().is_some() {
            info!("Undervolt: offsets on trial confirmed by the user; keeping them.");
        }
        "OK".to_string()
    }
}

impl UndervoltService {
    /// Store the core offset in the BIOS, for the next and later boots. There
    /// is no trial window because nothing changes until then; the crash guard
    /// covers a session that turns out to be unstable.
    async fn set_bios_offset(&self, plane: &str, offset_mv: i32) -> String {
        if !plane.eq_ignore_ascii_case("core") {
            if offset_mv == 0 {
                return "OK".to_string();
            }
            warn!("SetOffset: rejected plane='{plane}': the BIOS only has a core offset");
            return "FAIL: this BIOS can only change the core voltage offset".to_string();
        }

        // Locked until the outcome is known: a clean shutdown waits for it.
        let mut cfg = self.config.lock().await;
        let stored = match self.bios.read_retrying().await {
            Ok(Some(stored)) => stored,
            Ok(None) => return "FAIL: the hp-wmi driver was unloaded".to_string(),
            Err(e) => {
                warn!("SetOffset: {e}");
                return format!("FAIL: {e}");
            }
        };
        // An offset already stored by another tool may be below the usual limit.
        let (tj_max, _, _) = self.live_tj_max();
        let bounds = self.resolve_bounds(tj_max, Some(stored), None, None);
        let mv = offset_mv
            .clamp(bounds.core_min, bounds.core_max)
            .clamp(crate::bios_undervolt::MIN_MV, 0);
        let lowest = self.lowest_next_bios_mv(self.live_core_mv(), stored);
        if mv < lowest {
            warn!("SetOffset: rejected {mv} mV: no lower than {lowest} mV before a reboot");
            return format!("FAIL: go no lower than {lowest} mV, then reboot before going further");
        }

        // On record first: an offset the crash guard doesn't know about would
        // stay in the BIOS however often the laptop crashes.
        let before = cfg.clone();
        cfg.begin_bios_change(mv, stored);
        if let Err(e) = cfg.try_save_to(&self.config_path) {
            *cfg = before;
            warn!("SetOffset: could not save the voltage offset: {e}");
            return format!("FAIL: could not save the voltage offset: {e}");
        }
        if let Err(e) = self.bios.store(mv).await {
            warn!("SetOffset: {e}");
            // An error doesn't mean that nothing was stored.
            let now = self.bios.read_retrying().await;
            match now {
                Ok(Some(now)) if now == stored && now != mv => *cfg = before,
                Ok(Some(now)) => {
                    cfg.set("core", now, true);
                }
                // Unknown: both offsets stay on record.
                _ => {}
            }
            cfg.save_to(&self.config_path);
            if now != Ok(Some(mv)) {
                return format!("FAIL: {e}");
            }
        } else {
            cfg.set("core", mv, true);
            cfg.save_to(&self.config_path);
        }
        self.set_crash_on_record(false);
        info!("SetOffset: core offset {mv} mV stored in the BIOS; reboot to apply");
        "OK".to_string()
    }

    /// Write one plane's offset to the hardware (Intel MSR 0x150 with a
    /// readback check, or AMD Curve Optimizer through ryzenadj).
    fn write_plane(&self, plane: &str, idx: u32, mv: i32) -> Result<(), String> {
        if self.is_amd {
            if plane.eq_ignore_ascii_case("core") {
                let _ = std::process::Command::new("ryzenadj")
                    .arg(format!("--set-coall={}", mv))
                    .output();
            }
            return Ok(());
        }
        if !write_plane_offset(idx, mv) {
            warn!("SetOffset: MSR write failed for plane '{}'", plane);
            return Err("FAIL".to_string());
        }
        // Verify: read back and confirm
        if let Some(reply) = read_plane(idx) {
            let Some(read_mv) = parse_reply(reply, idx) else {
                // Not an offset, so it doesn't show that the BIOS locked it.
                warn!("SetOffset: verify failed: unexpected reply {reply:#x} for plane '{plane}'");
                return Err("FAIL: MSR voltage offset could not be verified".to_string());
            };
            let want_mv = unconvert_offset(convert_offset(mv));
            if (read_mv - want_mv).abs() > 2.0 {
                warn!(
                    "SetOffset: verify failed: wrote {}mV, read {}mV",
                    want_mv, read_mv
                );
                self.bios_locked
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                return Err("FAIL: MSR voltage offset readback verification failed".to_string());
            }
        }
        Ok(())
    }

    async fn start_trial(&self, plane: &str, previous: i32) {
        let id = TRIAL_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        join_trial(&mut *self.trial.lock().await, plane, previous, id);
        info!("Undervolt: {plane} offset on trial; reverting in {TRIAL_SECS} s unless confirmed");
        let svc = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(TRIAL_SECS)).await;
            svc.expire_trial(id).await;
        });
    }

    async fn expire_trial(&self, id: u64) {
        let t = {
            let mut g = self.trial.lock().await;
            match g.as_ref() {
                Some(t) if t.id == id => g.take(),
                _ => None,
            }
        };
        if let Some(t) = t {
            self.revert_planes(&t.revert, "reverted (not confirmed)")
                .await;
        }
    }

    /// Put planes back to their previous values (hardware and config) and
    /// note it in the change history.
    async fn revert_planes(&self, planes: &[(String, i32)], outcome: &str) {
        for (plane, mv) in planes {
            let Some(idx) = plane_index(plane) else {
                continue;
            };
            if let Err(e) = self.write_plane(plane, idx, *mv) {
                warn!("Undervolt: could not revert {plane} to {mv} mV: {e}");
                continue;
            }
            {
                let mut cfg = self.config.lock().await;
                cfg.offsets.insert(plane.clone(), *mv);
                cfg.save_to(&self.config_path);
            }
            warn!("Undervolt: {plane} offset {outcome}; back to {mv} mV");
            crate::history::record(
                "SetOffset",
                "change CPU voltage offsets",
                "sensitive",
                &format!("plane={plane:?} offset_mv={mv:?}"),
                &crate::authz::Caller {
                    uid: Some(0),
                    process: "omen-space-daemon".into(),
                    ..Default::default()
                },
                outcome,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    fn cfg_with_cache(mv: i32) -> super::UndervoltConfig {
        let mut c = super::UndervoltConfig::default();
        c.offsets.insert("cache".into(), mv);
        c
    }

    #[test]
    fn offsets_survive_a_clean_reboot() {
        // Session 1: the user applies an offset, then reboots normally.
        let mut c = cfg_with_cache(-50);
        c.arm();
        assert!(c.disarm_on_clean_shutdown());
        // Boot 2: nothing to recover, offset kept.
        assert_eq!(c.recover_after_unclean_shutdown(), None);
        assert_eq!(c.offsets["cache"], -50);
    }

    #[test]
    fn offsets_are_reset_after_a_crash() {
        let mut c = cfg_with_cache(-50);
        c.arm();
        // No clean shutdown (crash / freeze / power loss): the planes that
        // were set are reported so they can be zeroed in hardware too.
        assert_eq!(
            c.recover_after_unclean_shutdown(),
            Some(vec!["cache".to_string()])
        );
        assert!(c.offsets.values().all(|&v| v == 0));
        assert!(!c.pending_confirmation);
    }

    #[test]
    fn a_crash_in_a_later_session_still_resets() {
        let mut c = cfg_with_cache(-50);
        c.arm();
        assert!(c.disarm_on_clean_shutdown()); // clean reboot
        assert_eq!(c.recover_after_unclean_shutdown(), None); // boot 2: kept...
        c.arm(); // ...and re-armed when re-applied at startup
        assert!(c.recover_after_unclean_shutdown().is_some()); // boot 2 crashes -> reset on boot 3
        assert_eq!(c.offsets["cache"], 0);
    }

    #[test]
    fn clean_shutdown_without_offsets_changes_nothing() {
        let mut c = super::UndervoltConfig::default();
        assert!(!c.disarm_on_clean_shutdown());
    }

    #[test]
    fn saved_tcc_offset_is_restored_only_when_set_and_different() {
        use super::UndervoltService as U;
        assert!(
            U::should_restore_tcc(15, Some(3)),
            "boot reset to firmware default must be restored"
        );
        assert!(U::should_restore_tcc(15, None));
        assert!(!U::should_restore_tcc(15, Some(15)), "already applied");
        assert!(
            !U::should_restore_tcc(0, Some(3)),
            "0 is the never-set default; keep firmware offset"
        );
    }

    // ── Core offset through the HP BIOS ──────────────────────────────────────

    /// A laptop whose BIOS has `bios_mv` stored, with a saved config. Only the
    /// temporary files are touched: the CPU registers are marked unavailable.
    struct BiosLaptop {
        dir: std::path::PathBuf,
        svc: super::UndervoltService,
        boot: u32,
    }

    impl BiosLaptop {
        fn new(name: &str, bios_mv: i32, saved_core: i32, crashed: bool) -> Self {
            let dir =
                std::env::temp_dir().join(format!("omen-uv-bios-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("bios"), format!("{bios_mv}\n")).unwrap();
            let mut cfg = super::UndervoltConfig::default();
            cfg.offsets.insert("core".into(), saved_core);
            cfg.pending_confirmation = crashed;
            cfg.save_to(&dir.join("undervolt.json"));
            let svc = super::UndervoltService::with_paths(
                dir.join("undervolt.json"),
                super::BiosUndervolt::at(&dir.join("bios"), "boot-0"),
                false,
                false,
                false,
            );
            Self { dir, svc, boot: 0 }
        }

        /// Reboot, into a kernel with or without the driver.
        async fn next_session(&mut self, driver: bool) {
            self.boot += 1;
            self.restart_daemon(driver).await;
        }

        async fn restart_daemon(&mut self, driver: bool) {
            self.load_driver(driver);
            // Without the driver the BIOS still locks the CPU registers.
            self.svc = super::UndervoltService::with_paths(
                self.dir.join("undervolt.json"),
                super::BiosUndervolt::at(&self.dir.join("bios"), &format!("boot-{}", self.boot)),
                !driver,
                false,
                !driver,
            );
            self.svc.start().await;
        }

        fn load_driver(&self, loaded: bool) {
            let (here, gone) = (self.dir.join("bios"), self.dir.join("bios-unreachable"));
            let _ = if loaded {
                std::fs::rename(gone, here)
            } else {
                std::fs::rename(here, gone)
            };
        }

        /// The BIOS keeps what it has. (File permissions don't stop root.)
        fn refuse_bios_writes(&self, refuse: bool) {
            use std::os::unix::fs::PermissionsExt;
            let mode = if refuse { 0o444 } else { 0o644 };
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(self.dir.join("bios"), mode).unwrap();
        }

        /// The driver is there, but reading from it fails.
        fn break_bios_reads(&self, broken: bool) {
            let (here, aside) = (self.dir.join("bios"), self.dir.join("bios-aside"));
            if broken {
                std::fs::rename(&here, aside).unwrap();
                std::fs::create_dir(here).unwrap();
            } else {
                std::fs::remove_dir(&here).unwrap();
                std::fs::rename(aside, here).unwrap();
            }
        }

        /// Writes to the BIOS wait until the returned file is dropped; reads
        /// don't. This is a file lease (see fcntl(2)).
        fn hold_bios_writes(&self) -> std::fs::File {
            use std::os::fd::AsRawFd;
            const F_SETSIG: libc::c_int = 10; // <fcntl.h>, not in the libc crate
            let bios = std::fs::File::open(self.dir.join("bios")).unwrap();
            let fd = bios.as_raw_fd();
            // SAFETY: plain fcntl calls on a file descriptor that is open. The
            // signal sent when a writer shows up is one that is ignored.
            unsafe {
                assert_eq!(libc::fcntl(fd, F_SETSIG, libc::SIGURG), 0);
                assert_eq!(libc::fcntl(fd, libc::F_SETLEASE, libc::F_RDLCK), 0);
            }
            bios
        }

        fn bios_mv(&self) -> i32 {
            let text = std::fs::read_to_string(self.dir.join("bios")).unwrap();
            text.trim().parse().unwrap()
        }

        fn saved(&self) -> super::UndervoltConfig {
            super::UndervoltConfig::load_from(&self.dir.join("undervolt.json"))
        }

        async fn state(&self) -> serde_json::Value {
            serde_json::from_str(&self.svc.get_state().await).unwrap()
        }
    }

    impl Drop for BiosLaptop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn bios_core_offset_is_stored_and_guarded_without_a_trial() {
        let l = BiosLaptop::new("set", -100, 0, false);
        assert_eq!(l.svc.set_offset_inner("core".into(), -125).await, "OK");
        assert_eq!(l.bios_mv(), -125);
        assert_eq!(l.saved().offsets["core"], -125);
        assert!(l.saved().pending_confirmation, "crash guard armed");
        // Nothing changes until the reboot, so there is nothing to try out.
        assert!(l.state().await["trial_remaining_s"].is_null());
    }

    #[tokio::test]
    async fn bios_offset_stays_within_the_limits() {
        let l = BiosLaptop::new("limits", -170, 0, false);
        assert_eq!(l.svc.set_offset_inner("core".into(), -900).await, "OK");
        assert!(l.bios_mv() >= crate::bios_undervolt::MIN_MV);
        assert!(l.bios_mv() < -100);
        assert_eq!(l.svc.set_offset_inner("core".into(), 50).await, "OK");
        assert_eq!(l.bios_mv(), 0, "never an overvolt");
    }

    #[tokio::test]
    async fn a_large_drop_through_the_bios_needs_a_reboot_in_between() {
        let l = BiosLaptop::new("step", 0, 0, false);
        assert_eq!(l.state().await["core_min_before_reboot"], -50);
        let refused = l.svc.set_offset_inner("core".into(), -51).await;
        assert!(refused.contains("reboot"), "{refused}");
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
        assert!(!l.saved().pending_confirmation);

        // Several smaller steps don't get around it.
        assert_eq!(l.svc.set_offset_inner("core".into(), -50).await, "OK");
        let refused = l.svc.set_offset_inner("core".into(), -75).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        assert_eq!(l.bios_mv(), -50);
    }

    #[tokio::test]
    async fn a_reboot_is_asked_for_even_if_the_cpu_cannot_be_read() {
        // Kernel lockdown (Secure Boot) blocks the CPU registers.
        let l = BiosLaptop::new("lockdown", -100, 0, false);
        assert_eq!(l.state().await["reboot_pending"], false);
        assert_eq!(l.svc.set_offset_inner("core".into(), -125).await, "OK");
        assert_eq!(l.state().await["reboot_pending"], true);
        assert_eq!(l.svc.set_offset_inner("core".into(), -100).await, "OK");
        assert_eq!(l.state().await["reboot_pending"], false);
    }

    #[tokio::test]
    async fn a_large_offset_set_elsewhere_can_still_be_guarded() {
        // Set in Omen Gaming Hub since this session started.
        let l = BiosLaptop::new("adopt", 0, 0, false);
        std::fs::write(l.dir.join("bios"), "-137\n").unwrap();
        assert_eq!(l.svc.set_offset_inner("core".into(), -137).await, "OK");
        assert!(l.saved().pending_confirmation);
    }

    #[tokio::test]
    async fn only_the_core_offset_goes_through_the_bios() {
        let l = BiosLaptop::new("cache", -100, 0, false);
        let refused = l.svc.set_offset_inner("cache".into(), -50).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        // The app always sends both sliders; an untouched one is not an error.
        assert_eq!(l.svc.set_offset_inner("cache".into(), 0).await, "OK");
        assert_eq!(l.bios_mv(), -100);
    }

    #[tokio::test]
    async fn state_shows_what_the_bios_has_not_what_was_saved() {
        let l = BiosLaptop::new("state", -125, -130, false);
        let state = l.state().await;
        assert_eq!(state["backend"], "bios");
        assert_eq!(state["available"], true);
        assert_eq!(state["offsets"]["core"], -125);
        assert_eq!(state["voltage_locked"], false);
        assert!(state["lock_reason"].is_null());
        assert_eq!(state["core_max"], 0);
        assert!(state["core_min"].as_i64().unwrap() >= crate::bios_undervolt::MIN_MV.into());
    }

    #[tokio::test]
    async fn bios_offset_is_reset_after_a_crash() {
        let l = BiosLaptop::new("crash", -150, -150, true);
        l.svc.start().await;
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
    }

    #[test]
    fn saving_never_leaves_a_half_written_file() {
        let l = BiosLaptop::new("atomic", 0, -100, false);
        let (file, old) = (l.dir.join("undervolt.json"), l.dir.join("old"));
        std::fs::hard_link(&file, &old).unwrap();
        let before = std::fs::read_to_string(&old).unwrap();
        super::UndervoltConfig::default().save_to(&file);
        assert_eq!(l.saved().offsets["core"], 0);
        // Replaced as a whole: the old file was not written to.
        assert_eq!(std::fs::read_to_string(&old).unwrap(), before);
    }

    #[tokio::test]
    async fn an_offset_that_cannot_be_recorded_is_not_stored() {
        let l = BiosLaptop::new("norecord", 0, 0, false);
        std::fs::remove_file(l.dir.join("undervolt.json")).unwrap();
        std::fs::create_dir(l.dir.join("undervolt.json")).unwrap();
        let refused = l.svc.set_offset_inner("core".into(), -50).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        assert_eq!(l.bios_mv(), 0);
    }

    #[tokio::test]
    async fn an_offset_is_on_record_before_the_bios_has_it() {
        let l = BiosLaptop::new("inflight", -100, -100, false);
        l.svc.start().await;
        let busy = l.hold_bios_writes();
        let svc = l.svc.clone();
        let change = tokio::spawn(async move { svc.set_offset_inner("core".into(), -125).await });
        for _ in 0..200 {
            if l.saved().offsets["core"] == -125 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(l.bios_mv(), -100, "the BIOS is still busy");
        let record = std::fs::read(l.dir.join("undervolt.json")).unwrap();
        drop(busy);
        assert_eq!(change.await.unwrap(), "OK");
        assert_eq!(l.bios_mv(), -125);

        // Power loss at that point: the BIOS has the new offset, or still the
        // old one. Both were set here, so both are reset.
        for (bios_mv, after) in [(-125, 0), (-100, 0), (-90, -90)] {
            let lost = BiosLaptop::new("inflight-lost", bios_mv, 0, false);
            std::fs::write(lost.dir.join("undervolt.json"), &record).unwrap();
            let mut lost = lost;
            lost.next_session(true).await;
            assert_eq!(lost.bios_mv(), after, "BIOS had {bios_mv}");
        }
        // Once it is done, the old offset no longer counts as set here.
        std::fs::write(l.dir.join("bios"), "-100\n").unwrap();
        l.svc.start().await;
        assert_eq!(l.bios_mv(), -100);
    }

    #[test]
    fn a_backup_does_not_carry_an_unfinished_bios_change() {
        let mut cfg = super::UndervoltConfig::default();
        cfg.set("core", -100, true);
        cfg.begin_bios_change(-125, -100);
        let backup = serde_json::to_value(&cfg).unwrap();
        assert_eq!(backup["core_replacing"], -100);
        let imported = super::UndervoltConfig::validate_backup_section(backup).unwrap();
        assert!(imported.get("core_replacing").is_none(), "{imported}");
    }

    #[tokio::test]
    async fn a_refused_offset_leaves_the_old_one_guarded() {
        let l = BiosLaptop::new("refused", -100, -100, false);
        l.svc.start().await;
        l.refuse_bios_writes(true);
        let refused = l.svc.set_offset_inner("core".into(), -125).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        let saved = l.saved();
        assert_eq!(saved.offsets["core"], -100);
        assert!(saved.core_in_bios && saved.pending_confirmation);

        // One that was set elsewhere doesn't become ours.
        let foreign = BiosLaptop::new("refused-foreign", -100, 0, false);
        foreign.refuse_bios_writes(true);
        let refused = foreign.svc.set_offset_inner("core".into(), -125).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        assert_eq!(foreign.saved().offsets["core"], 0);
        assert!(!foreign.saved().pending_confirmation);
    }

    #[tokio::test]
    async fn an_offset_the_bios_has_despite_an_error_is_guarded() {
        let l = BiosLaptop::new("despite", -137, 0, false);
        l.refuse_bios_writes(true);
        assert_eq!(l.svc.set_offset_inner("core".into(), -137).await, "OK");
        assert_eq!(l.saved().offsets["core"], -137);
        assert!(l.saved().pending_confirmation);
    }

    #[tokio::test]
    async fn a_reset_the_bios_refused_is_tried_again() {
        let mut l = BiosLaptop::new("retry", -150, -150, true);
        l.refuse_bios_writes(true);
        l.svc.start().await;
        assert_eq!(l.bios_mv(), -150);
        // Ending this session cleanly doesn't make the offset a good one.
        l.svc.mark_clean_shutdown().await;
        assert_eq!(l.saved().offsets["core"], -150);
        assert!(l.saved().pending_confirmation, "crash not forgotten");

        l.refuse_bios_writes(false);
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
    }

    #[tokio::test]
    async fn a_crash_is_handled_even_if_the_bios_answers_late() {
        let l = BiosLaptop::new("late", -150, -150, true);
        l.break_bios_reads(true);
        let (svc, start) = (l.svc.clone(), std::time::Instant::now());
        let starting = tokio::spawn(async move { svc.start().await });
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        l.break_bios_reads(false);
        starting.await.unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
    }

    #[tokio::test]
    async fn a_bios_that_cannot_be_read_is_not_taken_for_a_missing_one() {
        let mut l = BiosLaptop::new("unreadable", -150, -150, true);
        l.break_bios_reads(true);
        l.svc = super::UndervoltService::with_paths(
            l.dir.join("undervolt.json"),
            super::BiosUndervolt::at(&l.dir.join("bios"), "boot-0"),
            true,
            false,
            true,
        );
        l.svc.start().await;
        let state = l.state().await;
        assert_eq!(state["backend"], "bios");
        assert_eq!(state["offsets"]["core"], -150);
        assert!(state["warning"].is_string());
        // Not even 0 may be reported as done: the BIOS still has its offset.
        let refused = l.svc.set_offset_inner("core".into(), 0).await;
        assert!(refused.starts_with("FAIL"), "{refused}");
        l.svc.mark_clean_shutdown().await;
        assert_eq!(l.saved().offsets["core"], -150);
        assert!(l.saved().pending_confirmation, "crash not forgotten");

        l.break_bios_reads(false);
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), 0);
    }

    #[tokio::test]
    async fn a_crash_is_handled_once_the_driver_is_back() {
        let mut l = BiosLaptop::new("crash-nodriver", -150, -150, false);
        l.next_session(true).await;
        // Crash, then a clean session on a kernel without the driver.
        l.next_session(false).await;
        l.svc.mark_clean_shutdown().await;
        assert_eq!(l.saved().offsets["core"], -150);
        assert!(l.saved().pending_confirmation, "crash not forgotten");

        l.next_session(true).await;
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
    }

    #[tokio::test]
    async fn a_session_without_the_driver_is_not_a_crash() {
        let mut l = BiosLaptop::new("nodriver", -150, -150, false);
        l.next_session(true).await;
        l.svc.mark_clean_shutdown().await;
        l.next_session(false).await;
        l.svc.mark_clean_shutdown().await;
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), -150);
        assert!(l.saved().pending_confirmation, "guarded again");
    }

    #[tokio::test]
    async fn reinstalling_the_driver_is_not_a_crash() {
        // The installer unloads it while the daemon is still running.
        let mut l = BiosLaptop::new("reinstall", -150, -150, false);
        l.next_session(true).await;
        l.load_driver(false);
        l.svc.mark_clean_shutdown().await;
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), -150);
        assert_eq!(l.saved().offsets["core"], -150);
    }

    #[tokio::test]
    async fn restarting_the_daemon_does_not_count_as_a_reboot() {
        // The CPU registers can't be read, so the daemon has to remember.
        let mut l = BiosLaptop::new("restart", 0, 0, false);
        l.svc.start().await;
        assert_eq!(l.svc.set_offset_inner("core".into(), -50).await, "OK");
        l.svc.mark_clean_shutdown().await;
        l.restart_daemon(true).await;
        assert_eq!(l.state().await["reboot_pending"], true);
        let refused = l.svc.set_offset_inner("core".into(), -100).await;
        assert!(refused.contains("reboot"), "{refused}");
        assert_eq!(l.bios_mv(), -50);

        l.svc.mark_clean_shutdown().await;
        l.next_session(true).await;
        assert_eq!(l.state().await["reboot_pending"], false);
        assert_eq!(l.svc.set_offset_inner("core".into(), -100).await, "OK");
    }

    #[tokio::test]
    async fn a_reset_after_a_crash_still_needs_a_reboot_after_a_restart() {
        let mut l = BiosLaptop::new("restart-reset", -100, -100, true);
        l.svc.start().await;
        assert_eq!(l.bios_mv(), 0);
        l.restart_daemon(true).await;
        assert_eq!(l.state().await["reboot_pending"], true);
    }

    #[tokio::test]
    async fn a_guess_does_not_loosen_the_step_limit() {
        // The BIOS defaults were loaded: 0 stored and running, -150 still saved.
        let l = BiosLaptop::new("guess", 0, -150, false);
        l.break_bios_reads(true);
        let state = l.state().await;
        assert_eq!(state["offsets"]["core"], -150, "the saved one, as a guess");
        assert!(state["core_min_before_reboot"].is_null());
        l.break_bios_reads(false);
        let refused = l.svc.set_offset_inner("core".into(), -100).await;
        assert!(refused.contains("reboot"), "{refused}");
        assert_eq!(l.bios_mv(), 0);
    }

    #[tokio::test]
    async fn an_offset_below_the_usual_limit_is_kept_as_it_is() {
        // Set in Omen Gaming Hub, and applied here to have it guarded.
        let l = BiosLaptop::new("below", -190, 0, false);
        assert_eq!(l.svc.set_offset_inner("core".into(), -190).await, "OK");
        assert_eq!(l.bios_mv(), -190);
        assert_eq!(l.saved().offsets["core"], -190);
        // Not an invitation to go lower.
        assert_eq!(l.svc.set_offset_inner("core".into(), -200).await, "OK");
        assert_eq!(l.bios_mv(), -190);
    }

    #[tokio::test]
    async fn state_requests_in_a_row_ask_the_bios_once() {
        // Anyone on the bus may ask for the state, and the BIOS is slow.
        let l = BiosLaptop::new("burst", -100, 0, false);
        assert_eq!(l.state().await["offsets"]["core"], -100);
        std::fs::write(l.dir.join("bios"), "-90\n").unwrap();
        assert_eq!(l.state().await["offsets"]["core"], -100, "asked again");
        // A change made here shows at once, one made elsewhere a bit later.
        assert_eq!(l.svc.set_offset_inner("core".into(), -110).await, "OK");
        assert_eq!(l.state().await["offsets"]["core"], -110);
        std::fs::write(l.dir.join("bios"), "-90\n").unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        assert_eq!(l.state().await["offsets"]["core"], -90);
    }

    #[tokio::test]
    async fn a_crash_without_the_driver_is_noticed_later() {
        // The BIOS applies the offset on every kernel.
        let mut l = BiosLaptop::new("crash-other-kernel", -150, -150, false);
        l.next_session(true).await;
        l.svc.mark_clean_shutdown().await;
        l.next_session(false).await; // crashes
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), 0);
        assert_eq!(l.saved().offsets["core"], 0);
    }

    #[tokio::test]
    async fn changing_offsets_without_the_driver_keeps_the_record() {
        let mut l = BiosLaptop::new("set-other-kernel", -100, -100, false);
        l.next_session(true).await; // crashes
        l.next_session(false).await;
        // The app sends the untouched core offset along with the cache one. The
        // locked register already reads that value, so it looked accepted. (The
        // register isn't there in this test; 0 takes the same path.)
        for (plane, mv) in [("core", -100), ("core", 0), ("cache", -50)] {
            let refused = l.svc.set_offset_inner(plane.into(), mv).await;
            assert!(refused.contains("driver"), "{plane} {mv}: {refused}");
        }
        l.svc.mark_clean_shutdown().await;
        assert!(l.saved().core_in_bios && l.saved().pending_confirmation);
        l.next_session(true).await;
        assert_eq!(l.bios_mv(), 0, "the crash was not forgotten");
    }

    #[test]
    fn replies_to_another_request_are_not_taken_for_the_core_offset() {
        // Replies from the documentation of the `undervolt` tool.
        assert_eq!(super::parse_reply(0x0, 0), Some(0.0));
        assert_eq!(super::parse_reply(0x400_0000_0000, 4), Some(0.0));
        assert_eq!(super::parse_reply(0x100_f340_0000, 1), Some(-99.609375));
        // The cache's offset, when the core's was asked for.
        assert_eq!(super::parse_reply(0x200_f340_0000, 0), None);
        // Still busy, and an error code.
        assert_eq!(super::parse_reply(0x8000_0010_0000_0000, 0), None);
        assert_eq!(super::parse_reply(0x1_f340_0000, 0), None);
    }

    #[test]
    fn replies_for_other_planes_may_leave_out_the_plane() {
        // From the notes in mihic/linux-intel-undervolt: GPU and cache.
        assert_eq!(super::parse_reply(0xf000_0000, 1), Some(-125.0));
        assert_eq!(super::parse_reply(0xecc0_0000, 2), Some(-150.390625));
        // One that names another plane, still busy, and an error code.
        assert_eq!(super::parse_reply(0x100_f000_0000, 2), None);
        assert_eq!(super::parse_reply(0x8000_0210_0000_0000, 2), None);
        assert_eq!(super::parse_reply(0x201_ecc0_0000, 2), None);
        assert_eq!(super::parse_reply(0x1_ecc0_0000, 2), None);
    }

    #[test]
    fn saved_offsets_remember_whether_the_core_one_is_in_the_bios() {
        let mut c = super::UndervoltConfig::default();
        c.set("core", -100, true);
        assert!(c.core_in_bios && c.pending_confirmation);
        c.set("cache", -50, false);
        assert!(c.core_in_bios, "only the core offset counts");
        assert_eq!(c.set("core", -80, false), -100);
        assert!(!c.core_in_bios, "now in the CPU register");
        c.set("core", 0, true);
        assert!(!c.core_in_bios, "nothing left in the BIOS");
        // Saved by a version that didn't record it.
        let old = r#"{"offsets":{"core":-137},"tcc_offset":0,"pending_confirmation":true}"#;
        let old: super::UndervoltConfig = serde_json::from_str(old).unwrap();
        assert_eq!((old.offsets["core"], old.core_in_bios), (-137, false));
    }

    #[tokio::test]
    async fn a_crash_does_not_touch_an_offset_set_elsewhere() {
        // Omen Gaming Hub changed it since: not ours to reset.
        let l = BiosLaptop::new("foreign", -125, -130, true);
        l.svc.start().await;
        assert_eq!(l.bios_mv(), -125);
    }

    #[tokio::test]
    async fn starting_up_rearms_the_guard_only_for_our_offset() {
        let ours = BiosLaptop::new("ours", -125, -125, false);
        ours.svc.start().await;
        assert_eq!(ours.bios_mv(), -125);
        assert!(ours.saved().pending_confirmation);

        let foreign = BiosLaptop::new("notours", -125, -130, false);
        foreign.svc.start().await;
        assert_eq!(foreign.bios_mv(), -125);
        assert!(!foreign.saved().pending_confirmation);
    }

    #[tokio::test]
    async fn without_bios_support_nothing_changes() {
        let l = BiosLaptop::new("none", 0, 0, false);
        std::fs::remove_file(l.dir.join("bios")).unwrap();
        assert_eq!(l.svc.set_offset_inner("core".into(), -50).await, "FAIL");
        assert_eq!(l.state().await["backend"], "msr");
        assert!(l.state().await["core_min_before_reboot"].is_null());
    }

    use super::is_cpu_voltage_locked;

    #[test]
    fn core_ultra_hx_is_voltage_locked() {
        assert!(is_cpu_voltage_locked("Intel(R) Core(TM) Ultra 9 275HX"));
        assert!(is_cpu_voltage_locked("Intel Core Ultra 7 155H"));
        assert!(is_cpu_voltage_locked(
            "13th Gen Intel(R) Core(TM) i7-13700H"
        ));
        assert!(!is_cpu_voltage_locked(
            "14th Gen Intel(R) Core(TM) i7-14700HX"
        ));
        assert!(!is_cpu_voltage_locked("AMD Ryzen 9 8940HX"));
    }
}

#[cfg(test)]
mod trial_tests {
    use super::*;

    #[test]
    fn only_large_and_deeper_offsets_are_tried() {
        // Intel: below -50 mV and deeper than before.
        assert!(needs_trial(false, 0, -60));
        assert!(needs_trial(false, -60, -80));
        assert!(!needs_trial(false, 0, -50));
        assert!(!needs_trial(false, -80, -60)); // backing off
        assert!(!needs_trial(false, -80, -80)); // re-applying
                                                // AMD Curve Optimizer counts.
        assert!(needs_trial(true, 0, -20));
        assert!(!needs_trial(true, 0, -15));
    }

    #[test]
    fn going_back_to_a_safe_value_leaves_the_trial() {
        let mut t = None;
        join_trial(&mut t, "core", 0, 1);
        join_trial(&mut t, "cache", 0, 2);
        // "Revert now": core back to 0 leaves; cache still on trial.
        leave_trial(&mut t, false, "core", 0);
        assert_eq!(t.as_ref().unwrap().revert, vec![("cache".to_string(), 0)]);
        // Still large compared with where it goes back to: stays.
        leave_trial(&mut t, false, "cache", -70);
        assert!(t.is_some());
        leave_trial(&mut t, false, "cache", -40);
        assert!(t.is_none());
        // No trial: nothing happens.
        leave_trial(&mut t, false, "core", 0);
        assert!(t.is_none());
    }

    #[test]
    fn planes_join_one_trial_keeping_the_first_value() {
        let mut t = None;
        join_trial(&mut t, "core", 0, 1);
        join_trial(&mut t, "cache", -10, 2);
        join_trial(&mut t, "core", -60, 3); // core again: keep 0
        let t = t.unwrap();
        assert_eq!(t.id, 3);
        assert_eq!(
            t.revert,
            vec![("core".to_string(), 0), ("cache".to_string(), -10)]
        );
    }

    #[test]
    fn lock_reasons() {
        assert_eq!(lock_reason(false, false, None, false), Some("unavailable"));
        assert_eq!(lock_reason(true, true, None, false), Some("cpu_model"));
        assert_eq!(
            lock_reason(true, false, Some("integrity"), false),
            Some("kernel_lockdown")
        );
        assert_eq!(lock_reason(true, false, Some("none"), true), Some("bios"));
        assert_eq!(lock_reason(true, false, Some("none"), false), None);
    }
}

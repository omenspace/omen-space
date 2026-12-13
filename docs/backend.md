# OMEN Space Backend Daemon (`omen-space-daemon`)

`omen-space-daemon` is the privileged Rust (`tokio` + `zbus`) system service executing all hardware operations behind the `org.hp.omen.*` D-Bus interfaces.

## Key Modules (`src/omen-space-daemon/src/`)

| File | Responsibility |
| :--- | :--- |
| `main.rs` | Initializes logging, hardware database (`boards.json`), battery hysteresis loop, hotkey monitor, and D-Bus services. |
| `platform.rs` | Top-level `org.hp.omen.Platform` service (`BatteryCare`, `BatteryLimitConfig`, `BypassBatteryLimit`, capability checks, hotkey events). |
| `battery_limit.rs` | Pure hysteresis state machine supporting WMI `battery_charge_mode` (`inhibit`/`hold`/`auto`) and native `charge_control_end_threshold`. |
| `mux.rs` | `org.hp.omen.Mux` service: resolves BIOS `gpu_mux_supported_modes` / `boards.json` capabilities, enforces valid switches, computes `reboot_pending`, and reads passive DRM/PCI D3cold topology. |
| `fan/` (`mod.rs`, `curves.rs`, `hwmon.rs`, `protection.rs`) | `org.hp.omen.Fan` service: BIOS thermal profiles, independent CPU & GPU custom fan curves, EC delegation, fan dust cleaning, and 3s-debounced thermal protection / EC max-latch recovery. |
| `power.rs` / `undervolt.rs` / `ryzen.rs` | Intel RAPL (`PL1`/`PL2`), `TCC Offset`, MSR voltage offsets (respecting `UV_LOCK`), GPU TGP/PPAB, and AMD Ryzen SMU tuning. |
| `game_automation.rs` / `power_automation.rs` / `gamemode.rs` | Shared per-app profile switching (`/etc/omen-space/app_profiles.json`), AC/DC power-source & external PM (`TLP` / `auto-cpufreq`) automation, and Feral GameMode state/D-Bus integration. |
| `netshape.rs` / `netprio.rs` / `netapps.rs` / `netdual.rs` / `netgames.rs` | `org.hp.omen.Network` Network Booster backend: CAKE + IFB (`omen-ifb0`) anti-bufferbloat shaping, `inet omen_space` nftables DSCP CS4 game prioritization & Steam/GameMode/launched-game detection, per-app `app.slice` bandwidth telemetry & rate limits, and Dual Force policy routing. |
| `settings_backup.rs` / `tuning_limits.rs` | `org.hp.omen.Settings` single-file JSON backup/restore (`ExportSettings`/`ImportSettings`) and dynamic hardware-aware CPU/RAPL/TCC/undervolt limit resolution from `boards.json` + sysfs. |
| `rgb/` (`mod.rs`, `hardware.rs`, `lamparray.rs`, `hid_per_key.rs`, `primax_map.rs`, `effects.rs`, `key_layout.rs`) & `desktop_rgb.rs` | 4-zone, 1-zone, lightbar, Desktop RGB, and HID per-key backends (Darfon, HP LampArray, SteelSeries, Primax `0xFF13` McuSDK2) with software animation & evdev reactive engines. |
| `hotkey_monitor.rs` / `evdev_monitor.rs` | Cross-device evdev listeners for the OMEN key, Quick HUD hotkey (`~/.config/omenspace/settings.json`), and reactive/ripple RGB typing events. |
| `sysmon/` (`mod.rs`, `interface.rs`, `gpu.rs`, `sensors.rs`, `stats.rs`, `network.rs`) | Non-waking, `D3cold`-safe telemetry collectors (CPU, NVML + passive PCI sysfs GPU specs, NVMe/SATA drives, battery health, chassis sensor, on-demand network throughput & ICMP latency/jitter). |
| `security.rs` / `authz.rs` / `history.rs` | `org.hp.omen.Security` service: system security posture audit (Secure Boot, MOK module signing, TPM, kernel lockdown, CPU mitigations, BIOS/fwupd, LUKS, firewall), Polkit `everyday`/`sensitive` caller authorization, and 500-entry change history (`/var/lib/omen-space-daemon/history.json`). |
| `privacy.rs` / `alerts.rs` | USB webcam authorization lock (`/etc/omen-space/privacy.json`), open `/dev/video*` process inspection, and opt-in USB BadUSB / new TCP listener alerts (`/etc/omen-space/alerts.json`). |
| `auto_updater.rs` | OTA version checks (`stable`/`canary`), `fwupd` firmware lookups, and root-owned `/var/cache/omen-space/repo` update orchestration with `OMEN_EXPECTED_COMMIT` verification. |

## Security Boundaries

- **D-Bus Policy & Polkit (`data/org.hp.omen.conf`, `data/org.hp.omen.policy`):** Restricts bus ownership to `root`, scopes method invocations to `root`, `omen-hw`, `wheel`, and `adm`, and enforces Polkit authorization (`org.hp.omen.everyday` for active local sessions; `org.hp.omen.sensitive` administrator authentication for voltage/TCC, power limits, thermal protection, GPU MUX, keyboard fixes, settings import, camera re-enable, and updates).
- **Root-Owned Updates:** In-app updates only execute a local checkout's `setup.sh` when the script, checkout, `.git/config`, `.git/hooks`, and every parent directory are root-owned and non-writable by others; otherwise they build from `/var/cache/omen-space/repo` (hooks disabled).
- **Input Validation:** Numeric bounds and allowlists are enforced in Rust before any sysfs, MSR, or WMI write occurs.

<div align="center">
  <img src="images/omenspace.png" alt="OMEN Space Logo" width="110" />

  # OMEN Space

  **Native Linux hardware control center for HP OMEN, Victus & Transcend laptops.**  
  Built from the ground up in **Rust** with **GTK4 & Libadwaita** for near-zero overhead.

  <p>
    <a href="https://github.com/omenspace/omen-space/releases/latest">
      <img src="https://img.shields.io/badge/Release-v2.8.2-e11d48?style=flat-square" alt="Release v2.8.2" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/License-GPL--3.0-10b981?style=flat-square" alt="License" />
    </a>
    <img src="https://img.shields.io/badge/Written%20in-Rust-f97316?style=flat-square" alt="Rust" />
    <img src="https://img.shields.io/badge/UI-GTK4%20%2B%20Libadwaita-3b82f6?style=flat-square" alt="GTK4" />
  </p>

  <p>
    <b>English</b> · <a href="docs/readme/README.tr.md">Türkçe</a> · <a href="docs/readme/README.es.md">Español</a> · <a href="docs/readme/README.zh-CN.md">简体中文</a>
  </p>

  <br />
  <img src="images/perf.png" width="92%" alt="OMEN Space — Performance & Pinned Telemetry Dock" />
</div>

---

## Overview

**OMEN Space** replaces bloated background utilities with a ~3 MB native Rust daemon and a responsive GTK4 desktop interface. It talks directly to HP WMI/ACPI interfaces, Embedded Controller (EC) registers, Intel RAPL / MSR, AMD Ryzen SMU, and USB HID lighting controllers over a privileged D-Bus service.

| Module | Capabilities |
| :--- | :--- |
| **Performance & Cooling** | `Eco`, `Balanced`, and `Performance` BIOS thermal profiles; compact **System PM** and **Battery Eco** header sync toggles (`TLP`/`auto-cpufreq` aware), software-smart `Auto` cooling, `Max` fan mode, independent CPU & GPU custom multi-point fan curves with one-click **New Preset** creation, **Delegate to EC**, fan dust-cleaning mode, and a boxless **pinned bottom telemetry dock** (`CPU`, `GPU`, `RAM`, `NVMe`, `Battery`). |
| **System Monitor** | Segmented **Hardware \| Network** tabs with live power, modes, and **Network** throughput summary strip; 60-second **Power / Temp / Load** charts for CPU & GPU, drive/battery telemetry, firmware metadata (`OS`, `BIOS`, `EC`, `NVIDIA`), and opt-in **Network Booster** (`CAKE` lag reduction, game traffic priority, `Dual Force`, per-app bandwidth caps). |
| **Power & Battery** | HP WMI `0x2B` / native battery charge limiter with hysteresis (`stop`/`start` thresholds, shutdown `hold` protection, one-shot 100% bypass), real-time Intel RAPL `PL1`/`PL2` power limits, `TCC Offset`, MSR undervolting (`UV_LOCK` detection), GPU Dynamic Boost (`cTGP`/`PPAB`), and AMD Ryzen SMU tuning. |
| **Graphics Switcher (MUX & PRIME)** | Hardware-gated **Hybrid**, **Discrete (dGPU)**, **Advanced Optimus**, and **Integrated** switching backed by BIOS `/sys/devices/platform/hp-wmi/gpu_mux_supported_modes`, live display routing, passive `D3cold` state, and one-click Steam/app **PRIME Offload** launch copy. |
| **RGB Studio** | 4-Zone OMEN, Single-Zone Victus, chassis Lightbar, Desktop RGB, and HID Per-Key RGB (Darfon `0d62:54bf` / `0d62:30bf` + Primax `0xFF13` McuSDK2) with daemon-hydrated preview, named per-key colour presets, physical lamp calibration, automatic OS keyboard layout detection (`EN`/`DE`/`TR-Q`/`IT`/`ES`), and low-latency animations. |
| **Quick Control HUD (`Shift+F2`, configurable)** | Native Libadwaita floating overlay with keyboard shortcuts (`1–3`, `Q/W/E`), cross-device evdev hotkey support, and a live telemetry bar synchronized with the system tray and main GUI. |
| **Unified Settings Hub** | Clean **General \| Updates \| Diagnostics** segmented hub with one-click GitHub **Full System Dump**, OTA + `fwupd` (LVFS) update checks, conflict detection, and per-app profiles. |
| **Security & Privacy** | Read-only system security posture checks (Secure Boot, MOK module signing, TPM, kernel lockdown, CPU mitigations, BIOS/fwupd, LUKS, firewall), split Polkit (`everyday`/`sensitive`) authorization with searchable change history, 60 s undervolt trial safety rails, USB webcam & microphone privacy lock, opt-in USB BadUSB / new TCP listener alerts, and root-owned in-app updates. |

---

## Installation

Run the one-line installer to automatically detect your distribution, install build dependencies, compile the workspace, and register the DKMS kernel drivers (`hp-wmi` & `hp-omen-extra`):

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --stable
```

To track the latest commits directly from `main`:

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --canary
```

<details>
<summary><b>Manual Build, Arch Linux (PKGBUILD), NixOS & Uninstall</b></summary>

#### Manual Install (Ubuntu/Debian, Fedora, Arch, openSUSE)
```bash
git clone https://github.com/omenspace/omen-space.git
cd omen-space
sudo ./setup.sh install
```

#### Arch Linux (`makepkg`)
```bash
git clone https://github.com/omenspace/omen-space.git
cd omen-space
makepkg -si
```

#### NixOS (Flakes)
```bash
nix profile install github:omenspace/omen-space
```

#### Update or Uninstall
```bash
sudo ./setup.sh update      # Pull latest changes, rebuild, and reinstall
sudo ./setup.sh uninstall   # Remove daemon, UI, and DKMS modules cleanly
```
</details>

---

## Interface Gallery

<p align="center">
  <img src="images/monitor.png" width="49%" alt="System Monitor" />
  <img src="images/undervolt.png" width="49%" alt="Power & Battery" />
</p>
<p align="center">
  <img src="images/mux.png" width="49%" alt="Graphics Switcher (MUX)" />
  <img src="images/keyboard.png" width="49%" alt="RGB Studio" />
</p>
<p align="center">
  <img src="images/appprofiles.png" width="49%" alt="Profile Manager" />
  <img src="images/settings.png" width="49%" alt="Settings Hub" />
</p>

<details>
<summary><b>More Views (Quick Control HUD, Updates, Diagnostics & Interactive CLI)</b></summary>
<br />
<p align="center">
  <img src="images/updater.png" width="49%" alt="Settings — Updates" />
  <img src="images/diagnostic.png" width="49%" alt="Settings — Diagnostics" />
</p>
<p align="center">
  <img src="images/overlay.png" width="46%" alt="OMEN Quick Control HUD" />
  <img src="images/cli.png" width="49%" alt="Interactive CLI" />
</p>
</details>

---

## Architecture

| Component | Role |
| :--- | :--- |
| **`omen-space-daemon`** | Root service (`systemd` & native `OpenRC`) managing WMI, ACPI, sysfs, EC, MSR/RAPL, and HID devices over D-Bus (`org.hp.omen.*`). |
| **`omen-gui`** | Native GTK4 + Libadwaita desktop application with lazy page startup, scalable UI (`Ctrl+Shift+Plus` / `Minus`), and instant localization (**English**, **Türkçe**, **Español**, **简体中文**, **Italiano**). |
| **`omen-overlay`** | Lightweight Quick Control HUD (default `Shift+F2`, configurable in Settings) synchronized in real time with the daemon and main GUI. |
| **`omen-tray`** | StatusNotifierItem system tray applet for quick profile switching and background hotkey handling. |
| **`omen-cli`** | Scriptable command-line interface and interactive TUI (`omen-cli system info`, `omen-cli overlay toggle`, `omen-cli system check-update`). |
| **`hp-omen-extra`** | Custom DKMS kernel driver package (`hp-wmi` + `hp-omen-extra`) with Secure Boot MOK auto-signing (`.ko.xz`/`.ko.zst`) exposing fan PWM, thermal profiles, GPU TGP/PPAB, and RGB zones. |

---

## What's New in v2.8.2

- **Security & Privacy Suite (`#489`, Steps 1–7):** Added the new **Security** sidebar tab (`org.hp.omen.Security`, `omen-cli security`), Polkit `everyday`/`sensitive` authorization, 500-entry change history, 60 s undervolt trial safety rails, USB camera + microphone privacy controls, opt-in BadUSB / TCP listener alerts, and root-owned `/var/cache/omen-space/repo` update verification.
- **Monitoring, GPU & Network Fixes:** Added **Freq** telemetry for CPU (`#479`) and GPU, sampled dGPU sensors cleanly while an external monitor keeps it awake, fixed `8C58` GPU cTGP/PPAB boost (`#486`), prevented undervolt reset across normal reboots, improved Dual Force detection for WireGuard/Proton VPN routing tables, and added `waiting_for_network` handling in Network Booster.
- **Verified Boards & Org Migration:** Moved upstream to the `omenspace` GitHub organization, added verified Victus 16-r0xxx `8BC2` (`#481`) and enabled WMI battery care verification on `878A` (`#474`).

For the full version history, see [CHANGELOG.md](CHANGELOG.md).

---

## Documentation & Security

- **[Changelog](CHANGELOG.md)** · **[Security Policy](SECURITY.md)**
- **[Architecture Map](docs/architecture.md)** · **[Backend Daemon](docs/backend.md)** · **[Kernel Driver](docs/driver.md)** · **[GUI](docs/gui.md)** · **[CLI](docs/cli.md)** · **[Contributing](docs/CONTRIBUTING.md)**

---

## Credits & License

### Core Team & Maintainers

<table>
  <tr>
    <td align="center"><a href="https://github.com/yunusemreyl"><img src="https://github.com/yunusemreyl.png?size=112" width="56" alt="yunusemreyl" /><br /><sub><b>yunusemreyl</b></sub></a><br /><sub>Founder &amp; Lead Developer</sub></td>
    <td align="center"><a href="https://github.com/EttoreCSenatore"><img src="https://github.com/EttoreCSenatore.png?size=112" width="56" alt="EttoreCSenatore" /><br /><sub><b>EttoreCSenatore</b></sub></a><br /><sub>Maintainer</sub></td>
    <td align="center"><a href="https://github.com/ktarxhun"><img src="https://github.com/ktarxhun.png?size=112" width="56" alt="ktarxhun" /><br /><sub><b>ktarxhun</b></sub></a><br /><sub>Core Team</sub></td>
    <td align="center"><a href="https://github.com/Dmitriy-Romanov"><img src="https://github.com/Dmitriy-Romanov.png?size=112" width="56" alt="Dmitriy-Romanov" /><br /><sub><b>Dmitriy-Romanov</b></sub></a><br /><sub>Core Team</sub></td>
    <td align="center"><a href="https://github.com/has2903"><img src="https://github.com/has2903.png?size=112" width="56" alt="has2903" /><br /><sub><b>has2903</b></sub></a><br /><sub>Triage &amp; Localization</sub></td>
    <td align="center"><a href="https://github.com/Megh-Rana"><img src="https://github.com/Megh-Rana.png?size=112" width="56" alt="Megh-Rana" /><br /><sub><b>Megh-Rana</b></sub></a><br /><sub>Triage</sub></td>
  </tr>
</table>

### Community Contributors

<a href="https://github.com/omenspace/omen-space/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=omenspace/omen-space" alt="OMEN Space Contributors" />
</a>

<details>
<summary><b>Community Testers, Translators &amp; Contributors</b></summary>

[@ManOfDiamond](https://github.com/ManOfDiamond), [@WoofahRayetCode](https://github.com/WoofahRayetCode), [@Lusty1455](https://github.com/Lusty1455), [@xcellsior](https://github.com/xcellsior), [@aloshy0](https://github.com/aloshy0), [@henfiber](https://github.com/henfiber), [@adrianatencia](https://github.com/adrianatencia), [@CodesRahul96](https://github.com/CodesRahul96), [@TitoTFP](https://github.com/TitoTFP), [@SafSaf0999](https://github.com/SafSaf0999), [@yijean34-source](https://github.com/yijean34-source), [@ASPRNG-PRGMR](https://github.com/ASPRNG-PRGMR), [@GarsGeekGM](https://github.com/GarsGeekGM), [@ShyVortex](https://github.com/ShyVortex), [@CrosserGamer](https://github.com/CrosserGamer), [@rayyanekaputra](https://github.com/rayyanekaputra), [@darmovys](https://github.com/darmovys), [@elsinoro](https://github.com/elsinoro), [@NotPittan](https://github.com/NotPittan), [@Alvaromarr](https://github.com/Alvaromarr), [@corruptnova](https://github.com/corruptnova), [@bill-finan](https://github.com/bill-finan), [@thatfrozenfrog](https://github.com/thatfrozenfrog), and [@ErenAkbar](https://github.com/ErenAkbar).

</details>

### License

Licensed under the **GPL-3.0 License**.  
*Disclaimer: OMEN Space is an independent open-source project and is not affiliated with or endorsed by HP Inc.*

<div align="center">
  <img src="../../images/omenspace.png" alt="Logo de OMEN Space" width="110" />

  # OMEN Space

  **Centro de control nativo en Linux para portátiles HP OMEN, Victus y Transcend.**  
  Escrito íntegramente en **Rust** con **GTK4 y Libadwaita** para un rendimiento instantáneo y mínimo consumo.

  <p>
    <a href="https://github.com/omenspace/omen-space/releases/latest">
      <img src="https://img.shields.io/badge/Versi%C3%B3n-v2.8.2-e11d48?style=flat-square" alt="Versión v2.8.2" />
    </a>
    <a href="../../LICENSE">
      <img src="https://img.shields.io/badge/Licencia-GPL--3.0-10b981?style=flat-square" alt="Licencia" />
    </a>
    <img src="https://img.shields.io/badge/Lenguaje-Rust-f97316?style=flat-square" alt="Rust" />
    <img src="https://img.shields.io/badge/Interfaz-GTK4%20%2B%20Libadwaita-3b82f6?style=flat-square" alt="GTK4" />
  </p>

  <p>
    <a href="../../README.md">English</a> · <a href="README.tr.md">Türkçe</a> · <b>Español</b> · <a href="README.zh-CN.md">简体中文</a>
  </p>

  <br />
  <img src="../../images/perf.png" width="92%" alt="OMEN Space — Rendimiento y Barra de Telemetría" />
</div>

---

## Descripción general

**OMEN Space** ofrece control total del hardware en Linux mediante un daemon nativo en Rust (~3 MB) y una interfaz moderna en GTK4 + Libadwaita.

| Módulo | Funciones principales |
| :--- | :--- |
| **Rendimiento y Refrigeración** | Perfiles térmicos `Eco`, `Balanced` y `Performance`; botones compactos **Sistema PM** y **Eco Batería** junto al encabezado de modos de rendimiento (con detección de `TLP`/`auto-cpufreq`), modos de ventilador `Auto`, `Max`, curvas independientes para CPU y GPU con botón rápido **Nuevo preajuste**, delegación al **EC**, limpieza de polvo y barra de telemetría inferior fija sin cajas (`CPU`, `GPU`, `RAM`, `NVMe`, `Batería`). |
| **Monitor del Sistema** | Pestañas segmentadas **Hardware \| Red**, barra resumen con potencia, modos activos y velocidad de **Red**; gráficos en tiempo real de 60 s para CPU y GPU, discos, batería, metadatos de firmware (`OS`, `BIOS`, `EC`, `NVIDIA`) y consola opcional **Network Booster** (`CAKE`, prioridad de juegos, `Dual Force` y límites por aplicación). |
| **Energía y Batería** | Limitador de carga de batería HP WMI `0x2B` / nativo con histéresis (`stop`/`start`, protección apagado `hold` y bypass único al 100 %), límites Intel RAPL `PL1`/`PL2`, `TCC Offset`, undervolt por MSR (`UV_LOCK`), GPU Dynamic Boost y ajustes AMD Ryzen SMU. |
| **Selector de Gráficos (MUX y PRIME)** | Cambio validado por hardware entre **Hybrid (MSHybrid)**, **Discrete (dGPU)**, **Advanced Optimus** e **Integrated**, enrutamiento de pantallas, estado pasivo `D3cold` y copia rápida de **PRIME Offload**. |
| **RGB Studio** | Iluminación RGB de 4 zonas, zona única (Victus), barra de luz frontal, Desktop RGB y teclado por tecla HID (Darfon `0d62:54bf` / `0d62:30bf` y Primax `0xFF13`) con vista previa sincronizada, preajustes por tecla guardados, calibración física y detección automática de distribución (`EN`/`DE`/`TR-Q`/`IT`/`ES`). |
| **Control Rápido (`Shift+F2`, configurable)** | Superposición flotante nativa en Libadwaita con atajos de teclado (`1–3`, `Q/W/E`), soporte de teclas en múltiples dispositivos y telemetría en vivo. |
| **Centro de Ajustes Unificado** | Pestañas **General \| Actualizaciones \| Diagnóstico** con volcado completo para GitHub, comprobación OTA + `fwupd` (LVFS) y perfiles automáticos por aplicación. |
| **Seguridad y Privacidad** | Auditoría de postura de seguridad (Secure Boot, firma MOK, TPM, bloqueo del kernel, mitigaciones de CPU, BIOS/fwupd, LUKS y cortafuegos), autorización Polkit (`everyday`/`sensitive`) con historial de cambios, prueba de 60 s para undervolt, bloqueo de cámara web y micrófono, alertas opcionales de BadUSB / puertos TCP y actualizaciones compiladas desde fuente propiedad de `root`. |

---

## Instalación rápida

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --stable
```

Para instalar directamente desde la rama `main` (canary):

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --canary
```

---

## Galería

<p align="center">
  <img src="../../images/monitor.png" width="49%" alt="Monitor del Sistema" />
  <img src="../../images/undervolt.png" width="49%" alt="Energía y Batería" />
</p>
<p align="center">
  <img src="../../images/mux.png" width="49%" alt="Selector de Gráficos (MUX)" />
  <img src="../../images/keyboard.png" width="49%" alt="RGB Studio" />
</p>
<p align="center">
  <img src="../../images/appprofiles.png" width="49%" alt="Gestor de Perfiles" />
  <img src="../../images/settings.png" width="49%" alt="Ajustes" />
</p>

<details>
<summary><b>Más vistas (Control Rápido, Actualizaciones, Diagnóstico y CLI)</b></summary>
<br />
<p align="center">
  <img src="../../images/updater.png" width="49%" alt="Ajustes — Actualizaciones" />
  <img src="../../images/diagnostic.png" width="49%" alt="Ajustes — Diagnóstico" />
</p>
<p align="center">
  <img src="../../images/overlay.png" width="46%" alt="OMEN Quick Control" />
  <img src="../../images/cli.png" width="49%" alt="CLI interactiva" />
</p>
</details>

---

## Novedades en v2.8.2

- **Suite de Seguridad y Privacidad (`#489`, Pasos 1–7):** Nueva pestaña lateral **Seguridad** (`org.hp.omen.Security`, `omen-cli security`), niveles Polkit (`everyday`/`sensitive`), historial de 500 cambios, prueba de seguridad de 60 s en undervolt, control de cámara USB y micrófono, alertas opcionales de BadUSB / TCP y verificación de actualizaciones en caché propiedad de `root`.
- **Monitorización, GPU y Red:** Telemetría de **Frecuencia** en CPU (`#479`) y GPU, lectura de sensores dGPU con monitor externo conectado, corrección cTGP/PPAB en `8C58` (`#486`), persistencia del undervolt tras reinicios normales, compatibilidad de Dual Force con VPN (WireGuard/Proton) y estado `waiting_for_network` en Network Booster.
- **Modelos verificados y organización:** Migración oficial a la organización `omenspace`, incorporación verificada de `8BC2` (Victus 16-r0xxx, `#481`) y activación verificada de cuidado de batería en `878A` (`#474`).

Consulta el historial completo en [CHANGELOG.md](../../CHANGELOG.md).

---

## Documentación y Seguridad

- **[Registro de cambios](../../CHANGELOG.md)** · **[Política de seguridad](../../SECURITY.md)** · **[Guía de instalación](../INSTALACION.es.md)**

---

## Licencia

Distribuido bajo la licencia **GPL-3.0**.  
*OMEN Space es un proyecto independiente de código abierto y no está afiliado ni respaldado por HP Inc.*

<div align="center">
  <img src="../../images/omenspace.png" alt="OMEN Space Logosu" width="110" />

  # OMEN Space

  **HP OMEN, Victus ve Transcend dizüstü bilgisayarlar için yerel Linux donanım kontrol merkezi.**  
  Sıfıra yakın sistem yükü için baştan sona **Rust** ile **GTK4 ve Libadwaita** kullanılarak geliştirilmiştir.

  <p>
    <a href="https://github.com/omenspace/omen-space/releases/latest">
      <img src="https://img.shields.io/badge/S%C3%BCr%C3%BCm-v2.8.2-e11d48?style=flat-square" alt="Sürüm v2.8.2" />
    </a>
    <a href="../../LICENSE">
      <img src="https://img.shields.io/badge/Lisans-GPL--3.0-10b981?style=flat-square" alt="Lisans" />
    </a>
    <img src="https://img.shields.io/badge/Dil-Rust-f97316?style=flat-square" alt="Rust" />
    <img src="https://img.shields.io/badge/Aray%C3%BCz-GTK4%20%2B%20Libadwaita-3b82f6?style=flat-square" alt="GTK4" />
  </p>

  <p>
    <a href="../../README.md">English</a> · <b>Türkçe</b> · <a href="README.es.md">Español</a> · <a href="README.zh-CN.md">简体中文</a>
  </p>

  <br />
  <img src="../../images/perf.png" width="92%" alt="OMEN Space — Performans ve Sabit Telemetri Çubuğu" />
</div>

---

## Genel Bakış

**OMEN Space**, ağır arka plan araçlarının yerini ~3 MB boyutunda yerel bir Rust daemon'ı ve akıcı bir GTK4 masaüstü arayüzü ile alır. Yetkili bir D-Bus servisi üzerinden doğrudan HP WMI/ACPI arayüzleri, Embedded Controller (EC) yazmaçları, Intel RAPL / MSR, AMD Ryzen SMU ve USB HID aydınlatma denetleyicileriyle iletişim kurar.

| Modül | Özellikler |
| :--- | :--- |
| **Performans ve Soğutma** | `Eco`, `Balanced` ve `Performance` BIOS termal profilleri; **Performans Modları** başlığında kompakt **Sistem PM** ve **Pil Eco** senkronizasyon düğmeleri (`TLP`/`auto-cpufreq` korumalı), akıllı `Auto` soğutma, `Max` fan modu, tek tıkla **Yeni Önayar** kaydıyla bağımsız CPU & GPU çok noktalı özel fan eğrileri, **EC'ye Devret**, fan toz temizleme modu ve sabit **alt telemetri çubuğu** (`CPU`, `GPU`, `RAM`, `NVMe`, `Pil`). |
| **Sistem İzleme** | Ayrılmış **Donanım \| Ağ** sekmeleri, canlı sistem gücü, modlar ve **Ağ** hızı özet şeridi; CPU & GPU için 60 saniyelik **Güç / Sıcaklık / Yük** grafikleri, disk/pil telemetrisi, firmware bilgileri (`OS`, `BIOS`, `EC`, `NVIDIA`) ve isteğe bağlı **Network Booster** (`CAKE` gecikme azaltma, oyun önceliği, `Dual Force`, uygulama başına bant genişliği). |
| **Güç ve Pil** | Histerezisli HP WMI `0x2B` / yerel pil şarj sınırlayıcı (`stop`/`start` eşikleri, kapalıyken `hold` koruması, tek seferlik %100 baypas), gerçek zamanlı Intel RAPL `PL1`/`PL2` güç limitleri, `TCC Offset`, MSR voltaj düşürme (`UV_LOCK` algılama), GPU Dynamic Boost (`cTGP`/`PPAB`) ve AMD Ryzen SMU ayarları. |
| **Grafik Seçici (MUX & PRIME)** | BIOS `/sys/devices/platform/hp-wmi/gpu_mux_supported_modes` destekli donanım doğrulamalı **Hybrid**, **Discrete (dGPU)**, **Advanced Optimus** ve **Integrated** geçişi, canlı ekran yönlendirmesi, pasif `D3cold` durumu ve tek tıkla Steam/uygulama **PRIME Offload** başlatma komutu kopyalama. |
| **RGB Stüdyosu** | 4 Bölgeli OMEN, Tek Bölgeli Victus, kasa Lightbar'ı, Desktop RGB ve tuş bazlı HID RGB (Darfon `0d62:54bf` / `0d62:30bf` + Primax `0xFF13` McuSDK2); daemon senkronlu önizleme, kayıtlı tuş önayarları, fiziksel lamba kalibrasyonu, otomatik işletim sistemi klavye düzeni algılama (`EN`/`DE`/`TR-Q`/`IT`/`ES`) ve düşük gecikmeli animasyonlar. |
| **Hızlı Kontrol HUD (`Shift+F2`, özelleştirilebilir)** | Klavye kısayolları (`1–3`, `Q/W/E`), çoklu cihaz evdev kısayol desteği ve sistem tepsisi ile ana arayüzle anlık senkronize canlı telemetri çubuğuna sahip yerel Libadwaita yüzen katmanı. |
| **Birleşik Ayar Merkezi** | Tek tıkla GitHub **Tam Sistem Dökümü**, OTA + `fwupd` (LVFS) güncelleme denetimi, çakışma algılama, Feral GameMode tetikleyicisi, tek dosyada ayar yedekleme/geri yükleme ve uygulama bazlı profiller içeren **Genel \| Güncellemeler \| Tanılama** sekmeleri. |
| **Güvenlik ve Gizlilik** | Salt okunur sistem güvenliği denetimleri (Secure Boot, MOK modül imzalama, TPM, kernel lockdown, CPU açık azaltmaları, BIOS/fwupd, LUKS, güvenlik duvarı), aranabilir değişiklik geçmişine sahip bölünmüş Polkit (`everyday`/`sensitive`) yetkilendirmesi, 60 sn voltaj düşürme deneme koruması, USB kamera/mikrofon gizlilik kilidi, isteğe bağlı BadUSB / yeni TCP dinleyici uyarıları ve root sahipliğinde güncelleme doğrulaması. |

---

## Kurulum

Dağıtımınızı otomatik olarak algılamak, derleme bağımlılıklarını kurmak, çalışma alanını derlemek ve DKMS çekirdek sürücülerini (`hp-wmi` & `hp-omen-extra`) kaydetmek için tek satırlık kurulum komutunu çalıştırın:

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --stable
```

`main` dalındaki en güncel commit'leri doğrudan takip etmek için:

```bash
curl -sSL https://raw.githubusercontent.com/omenspace/omen-space/main/install.sh | sudo bash -s -- --canary
```

<details>
<summary><b>Manuel Kurulum, Arch Linux (PKGBUILD), NixOS ve Kaldırma</b></summary>

#### Manuel Kurulum (Ubuntu/Debian, Fedora, Arch, openSUSE)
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

#### Güncelleme veya Kaldırma
```bash
sudo ./setup.sh update      # Son değişiklikleri çek, yeniden derle ve kur
sudo ./setup.sh uninstall   # Daemon, arayüz ve DKMS modüllerini temiz şekilde kaldır
```
</details>

---

## Arayüz Galerisi

<p align="center">
  <img src="../../images/monitor.png" width="49%" alt="Sistem İzleme" />
  <img src="../../images/undervolt.png" width="49%" alt="Güç ve Pil" />
</p>
<p align="center">
  <img src="../../images/mux.png" width="49%" alt="Grafik Seçici (MUX)" />
  <img src="../../images/keyboard.png" width="49%" alt="RGB Stüdyosu" />
</p>
<p align="center">
  <img src="../../images/appprofiles.png" width="49%" alt="Profil Yöneticisi" />
  <img src="../../images/settings.png" width="49%" alt="Ayarlar Merkezi" />
</p>

<details>
<summary><b>Diğer Görünümler (Hızlı Kontrol HUD, Güncellemeler, Tanılama ve Etkileşimli CLI)</b></summary>
<br />
<p align="center">
  <img src="../../images/updater.png" width="49%" alt="Ayarlar — Güncellemeler" />
  <img src="../../images/diagnostic.png" width="49%" alt="Ayarlar — Tanılama" />
</p>
<p align="center">
  <img src="../../images/overlay.png" width="46%" alt="OMEN Hızlı Kontrol HUD" />
  <img src="../../images/cli.png" width="49%" alt="Etkileşimli CLI" />
</p>
</details>

---

## Mimari

| Bileşen | Rolü |
| :--- | :--- |
| **`omen-space-daemon`** | D-Bus (`org.hp.omen.*`) üzerinden WMI, ACPI, sysfs, EC, MSR/RAPL ve HID cihazlarını yöneten root servisi (`systemd` ve yerel `OpenRC`). |
| **`omen-gui`** | Gecikmesiz sayfa başlatmalı, ölçeklenebilir arayüzlü (`Ctrl+Shift+Artı` / `Eksi`) ve anlık yerelleştirmeli (**English**, **Türkçe**, **Español**, **简体中文**, **Italiano**) yerel GTK4 + Libadwaita masaüstü uygulaması. |
| **`omen-overlay`** | Daemon ve ana arayüz ile gerçek zamanlı senkronize çalışan hafif Hızlı Kontrol HUD'u (varsayılan `Shift+F2`, Ayarlar'dan değiştirilebilir). |
| **`omen-tray`** | Hızlı profil geçişi ve arka plan kısayol dinleme için StatusNotifierItem sistem tepsisi uygulaması. |
| **`omen-cli`** | Betiklenebilir komut satırı arayüzü ve etkileşimli TUI (`omen-cli system info`, `omen-cli overlay toggle`, `omen-cli system check-update`). |
| **`hp-omen-extra`** | Fan PWM, termal profiller, GPU TGP/PPAB ve RGB bölgelerini sunan, Secure Boot MOK otomatik imzalamalı (`.ko.xz`/`.ko.zst`) özel DKMS çekirdek sürücü paketi (`hp-wmi` + `hp-omen-extra`). |

---

## v2.8.2 Yenilikleri

- **Güvenlik ve Gizlilik Paketi (`#489`, Adım 1–7):** Yeni **Güvenlik** sekmesi (`org.hp.omen.Security`, `omen-cli security`), Polkit `everyday`/`sensitive` yetkilendirmesi, 500 kayıtlık değişiklik geçmişi, 60 sn voltaj düşürme deneme koruması, USB kamera ve mikrofon gizlilik denetimleri, isteğe bağlı BadUSB / TCP dinleyici uyarıları ve root sahipliğindeki `/var/cache/omen-space/repo` güncelleme doğrulaması eklendi.
- **İzleme, GPU ve Ağ Düzeltmeleri:** CPU (`#479`) ve GPU için **Frekans** telemetrisi eklendi; harici monitör bağlıyken uyanık kalan dGPU sensörleri doğru okunuyor; `8C58` GPU cTGP/PPAB artışı düzeltildi (`#486`); normal yeniden başlatmalarda undervolt sıfırlanması giderildi; WireGuard/Proton VPN yönlendirme tabloları için Dual Force uyumluluğu ve Network Booster `waiting_for_network` durumu iyileştirildi.
- **Doğrulanmış Kartlar ve Organizasyon Taşınması:** Proje `omenspace` GitHub organizasyonuna taşındı; `8BC2` (`Victus 16-r0xxx`, `#481`) doğrulandı ve `878A` (`#474`) için WMI pil koruma desteği etkinleştirildi.

Tüm sürüm geçmişi için [CHANGELOG.md](../../CHANGELOG.md) dosyasına bakın.

---

## Belgelendirme ve Güvenlik

- **[Değişiklik Günlüğü (Changelog)](../../CHANGELOG.md)** · **[Güvenlik Politikası](../../SECURITY.md)**
- **[Mimari Haritası](../architecture.md)** · **[Arka Uç Daemon](../backend.md)** · **[Çekirdek Sürücüsü](../driver.md)** · **[Arayüz](../gui.md)** · **[CLI](../cli.md)** · **[Katkıda Bulunma](../CONTRIBUTING.md)**

---

## Katkıda Bulunanlar ve Lisans

**GPL-3.0 Lisansı** ile lisanslanmıştır.

- **[yunusemreyl](https://github.com/yunusemreyl)** — Baş Geliştirici
- **[tuxov](https://github.com/tuxov)** — Çekirdek Modülü Lideri
- Topluluk katkıcıları: [@aloshy0](https://github.com/aloshy0), [@henfiber](https://github.com/henfiber), [@adrianatencia](https://github.com/adrianatencia), [@CodesRahul96](https://github.com/CodesRahul96), [@xcellsior](https://github.com/xcellsior), [@TitoTFP](https://github.com/TitoTFP), [@SafSaf0999](https://github.com/SafSaf0999), [@yijean34-source](https://github.com/yijean34-source), [@ManOfDiamond](https://github.com/ManOfDiamond), [@ASPRNG-PRGMR](https://github.com/ASPRNG-PRGMR), [@WoofahRayetCode](https://github.com/WoofahRayetCode), [@ktarxhun](https://github.com/ktarxhun), [@Dmitriy-Romanov](https://github.com/Dmitriy-Romanov), [@Megh-Rana](https://github.com/Megh-Rana), [@GarsGeekGM](https://github.com/GarsGeekGM), [@ShyVortex](https://github.com/ShyVortex), [@CrosserGamer](https://github.com/CrosserGamer), [@rayyanekaputra](https://github.com/rayyanekaputra), [@darmovys](https://github.com/darmovys), [@elsinoro](https://github.com/elsinoro), [@NotPittan](https://github.com/NotPittan), [@EttoreCSenatore](https://github.com/EttoreCSenatore), [@Lusty1455](https://github.com/Lusty1455), [@Alvaromarr](https://github.com/Alvaromarr), [@corruptnova](https://github.com/corruptnova) ve [@has2903](https://github.com/has2903).

*Sorumluluk Reddi: OMEN Space bağımsız bir açık kaynak projesidir; HP Inc. ile bağlantılı değildir ve HP Inc. tarafından desteklenmemektedir.*

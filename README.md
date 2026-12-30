<div align="center">

<img src="assets/icon.png" alt="Aeris Fan Icon" width="88" height="88" />

# Aeris Fan

**A lightweight, native Rust fan controller for Acer laptops on Windows.**

Custom fan curves, automatic Game Mode, and a quick tray flyout in a single **~850 KB** executable.

[![Latest Release](https://img.shields.io/github/v/release/ARareUsername/aeris-fan?style=flat-square&color=d4a559)](https://github.com/ARareUsername/aeris-fan/releases/latest)
[![Binary Size](https://img.shields.io/badge/binary-~850%20KB-2b2a29?style=flat-square)](#)
[![Background RAM](https://img.shields.io/badge/RAM-~5%20MB-2b2a29?style=flat-square)](#)
[![Windows 11](https://img.shields.io/badge/Windows-10%20%2F%2011-2b2a29?style=flat-square)](#)
[![License: MIT](https://img.shields.io/badge/license-MIT-2b2a29?style=flat-square)](LICENSE)

<br />

<img src="assets/curves.png" alt="Aeris Fan Curve Editor" width="760" />

</div>

---

## Why Aeris Fan Exists

OEM laptop utilities like **NitroSense** and **PredatorSense** are bloated, slow to open, and ship with heavy background services (`PSSvc`, `PSAgent`) that sit in memory doing far more than controlling fans. Worse, they don't give you real custom fan curves, don't automatically switch profiles when you launch a game, and often overwrite your CPU power limits or GPU tuning when you only wanted faster fans.

Generic fan tools like NBFC frequently can't reach the laptop's full OEM max RPM or rely on fragile community EC configs.

**Aeris Fan** talks directly to the same Acer WMI hardware interface (`root\WMI\AcerGamingFunction`) that NitroSense uses, without any of the OEM bloat. It is written from scratch in pure Rust with native Win32, Direct2D, DirectWrite, and Windows 11 DWM glass:

- **Zero Electron, zero WebView2, zero .NET runtime.**
- **~850 KB** single executable (service, tray, CLI, Quick Flyout, and Curve Editor all in one).
- **~5 MB** total background RAM (`~2.5 MB` Windows Service + `~2.6 MB` tray; **0 MB** UI RAM when closed).
- **Fans-only by design.** Never touches CPU SMU/TDP limits or GPU voltage/clocks, so it plays cleanly alongside Windows power plans and any third-party tuning tools.

## Who Is This For?

- **Acer Aspire, Nitro, and Predator laptop owners** who want to uninstall or disable NitroSense (`PSSvc`) while keeping full hardware fan speed range (including true OEM Max RPM).
- **Gamers who want hands-off cooling:** automatic fan profile switching when a game launches, with a configurable post-game cooldown so your laptop finishes cooling down before the fans drop back to quiet.
- **Anyone who wants a fast, native, fans-only tool:** lightweight, stays out of the way, blends naturally into Windows 11, and won't interfere with your existing power plans or third-party tuning apps.

---

## Highlights

<div align="center">
  <img src="assets/flyout.png" alt="Aeris Fan Quick Flyout" width="340" />
</div>

- **Quick Flyout:** Click the tray icon (or taskbar pin) for instant live CPU/GPU temps & RPM, `Auto | Curve | Manual | Max` switching, profile selection, manual pill sliders, and a Game Mode toggle. Dismisses on click-outside or `Esc`.
- **Full Custom Fan Curves:** Independent CPU & GPU curves or **Linked (max temp)** mode, 1°C / 1% free dragging, double-click to add nodes, right-click to delete, granular keyboard & stepper editing, a distinct live sensor beacon, and a **15-second Test** preview before saving.
- **Automatic Game Mode:** Detects games in watched folders (Steam libraries or any custom folder) or custom `.exe` entries (`+ Running app` picker or `.exe` browser), supports per-game profile overrides, and includes a post-game cooldown (`0s / 30s / 45s / 60s`).
- **AC vs Battery Awareness:** Automatically switches between your preferred plugged-in and battery fan profiles.
- **Adaptive Windows 11 Glass UI:** Automatically extracts a unified accent color from your desktop wallpaper (with 8 built-in presets), supports `Dark | Light | System` themes, `Live | Wallpaper (Mica) | Solid` backgrounds, `100% | 110% | 125% | 140%` crisp vector scaling, custom fonts, and native refresh-rate VSync spring animations (`0%` idle CPU when settled).
- **Hardware Fail-Safe:** Automatically hands fan control back to BIOS `Auto` on service stop, crash, or repeated sensor read failures.

---

## More Screenshots

<p align="center">
  <img src="assets/games.png" alt="Aeris Fan Games Tab" width="49%" />
  <img src="assets/settings.png" alt="Aeris Fan Settings Tab" width="49%" />
</p>

---

## Hardware Compatibility

Aeris Fan uses Acer's `root\WMI\AcerGamingFunction` WMI provider (fan IDs `1` CPU and `4` GPU, 1% speed granularity, direct EC sensor reads that do not wake an idle dGPU).

| Status | Hardware |
| :--- | :--- |
| **Verified** | Acer Aspire 7 **A715-42G** |
| **Expected to work** | Acer Nitro 5 / Nitro 16 / Aspire Gaming / Predator models that expose `root\WMI\AcerGamingFunction` (the same WMI class used by NitroSense) |

> **Tip:** Before installing, you can verify your laptop supports the WMI interface by running this in PowerShell:
> ```powershell
> Get-CimInstance -Namespace root\WMI -ClassName AcerGamingFunction
> ```

---

## Installation

### Quick Install (Recommended)

1. Download **`aeris-fan.exe`** from the [Latest Release](https://github.com/ARareUsername/aeris-fan/releases/latest).
2. Open an **Administrator PowerShell** in your download folder and run:
   ```powershell
   .\aeris-fan.exe install
   ```
   This installs `aeris-fan.exe` to `C:\Program Files\aeris-fan\`, registers and starts the `aeris-fan` Windows Service (`LocalSystem`), creates a Start Menu shortcut, and registers it in **Windows Settings -> Apps -> Installed apps**.
3. Launch **Aeris Fan** from the Start Menu (enable **Start with Windows** in `Settings` if you want the tray icon on login).

### Replacing NitroSense (`PSSvc`)

Once you've verified Aeris Fan reads your temps and controls your fans, you can disable Acer's NitroSense service so the two don't fight over fan speeds:

```powershell
Stop-Service PSSvc -ErrorAction SilentlyContinue
Set-Service PSSvc -StartupType Disabled
```

### Troubleshooting & Migrating from Other Fan Tools

- **No PawnIO or third-party kernel driver needed:** Aeris Fan talks directly to Acer's built-in `root\WMI\AcerGamingFunction` interface.
- **GPU temp reads `0°C` while GPU RPM shows:**
  - If you previously used **FanControl** (with **PawnIO** / LibreHardwareMonitor) or **NBFC**, stop and uninstall them (including PawnIO if nothing else on your PC uses it). Polling the Embedded Controller (EC) from two tools at the same time causes EC port contention and can make `0x0A01` GPU temperature reads return `0`.
  - On Optimus laptops, the dGPU may also report `0°C` while asleep in D3cold on the desktop until a game or GPU workload wakes it.

### Updating

Open **Settings -> Check updates** for one-click in-place updates from GitHub Releases (no reinstall needed), or run:

```powershell
aeris-fan update
```

### Uninstall

Uninstall cleanly from **Windows Settings -> Apps -> Installed apps -> Aeris Fan**, or run in an Administrator PowerShell:

```powershell
"C:\Program Files\aeris-fan\aeris-fan.exe" uninstall
```

Your fans immediately fail-safe back to BIOS `Auto`.

---

## CLI Reference

`aeris-fan.exe` is also a full CLI (attaches to the parent console when invoked with a command, zero console flash when launched from GUI):

```text
aeris-fan status                   Show live CPU/GPU/SYS temps, RPM, active profile, and power source
aeris-fan auto                     Switch to BIOS Auto
aeris-fan quiet | gaming | max     Switch to a built-in or custom profile
aeris-fan profile <name>           Switch to any named curve profile
aeris-fan set <cpu%> [gpu%]        Set manual fan speeds (0-100)
aeris-fan clear                    Clear manual override and return to automatic rules
aeris-fan update                   Check GitHub Releases and install the latest update
aeris-fan --flyout                 Open or toggle the Quick Flyout
aeris-fan --ui                     Open the Full Curve Editor & Settings window
aeris-fan --tray                   Run the system tray icon
```

Configuration is stored as human-readable TOML at `C:\ProgramData\aeris-fan\config.toml`.

---

## Architecture & Building from Source

The workspace is split into two crates:

- **`crates/fan-core`**: Pure-Rust fan curve interpolation, hysteresis, ramp smoothing, TOML config, `FanBackend` trait, and the Acer WMI backend (`acer_wmi.rs`).
- **`crates/fan-app`**: Single native Windows binary containing the Windows Service (`service.rs`), Named Pipe IPC (`ipc.rs`), game detector (`detector.rs`), CLI (`cli.rs`), system tray (`tray.rs`), Quick Flyout (`flyout.rs`), Full Window Direct2D UI (`ui.rs`), and wallpaper/DWM theme engine (`theme.rs`).

### Build Requirements

- Windows 10/11 (x64)
- [Rust toolchain](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools (C++ workload + Windows SDK)

```powershell
git clone https://github.com/ARareUsername/aeris-fan.git
cd aeris-fan
cargo test --workspace
cargo build --release
# Output: target\release\aeris-fan.exe
```

---

## License

Released under the [MIT License](LICENSE).

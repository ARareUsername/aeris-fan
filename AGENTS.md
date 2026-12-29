# aeris-fan — Project Guide

Ultra-lightweight (~2–4 MB single native Rust binary) Windows fan-control daemon, CLI, tray widget, and Smooth-styled curve editor.

## Rules (ponytail)
- Smallest complete solution. No unused abstractions, wrappers, or extra crates.
- Never touch CPU/GPU power limits or Acer `SetGamingProfile` (fans only).
- Always fail-safe back to BIOS `Auto` (`0x410009`) on service stop, sensor error, or crash.
- Every non-trivial module must include focused unit tests.
- Document any intentional shortcut with `// shortcut: <limit>, <when to upgrade>`.

## Verified Acer Aspire A715-42G (BIOS V1.10) WMI Protocol
- Namespace: `root\WMI`
- Class: `AcerGamingFunction`
- Instance path: `AcerGamingFunction.InstanceName="ACPI\\PNP0C14\\APGe_0"` (query dynamically via `SELECT * FROM AcerGamingFunction`, fallback to first instance)
- Requires Administrator / `SYSTEM` privileges.
- **COM WMI Type Quirk:** `CIM_UINT64` method inputs (`gmInput`) MUST be passed as `VT_BSTR` (decimal string, e.g. `"4259849"`), and `CIM_UINT32` inputs as `VT_I4`. `gmOutput` (`uint64`) comes back as `VT_BSTR` (parse decimal `u64`) or `VT_UI8`/`VT_I8`.
- **Fan IDs (`GetGamingFanSpeed(UInt32)` / `SetGamingFanSpeed(UInt64)`):**
  - CPU Fan = `1`, GPU Fan = `4`
  - `SetGamingFanSpeed` input: `fan_id as u64 | ((pct.clamp(0, 100) as u64) << 8)` (1% granularity verified)
  - `GetGamingFanSpeed` output: `byte0 == 0x00` (OK), `byte1` = speed %
- **Fan Behavior (`GetGamingFanBehavior(UInt32)` / `SetGamingFanBehavior(UInt64)`):**
  - Auto (CPU+GPU): `0x410009`
  - Max/Turbo (CPU+GPU): `0x820009`
  - Custom (CPU+GPU): `0xC30009`
- **Live Sensors (`GetGamingSysInfo(UInt32) -> UInt64`):**
  - `byte0 == 0x00` (OK), value = `((out >> 8) & 0xFFFF) as u16`
  - `0x0101` = CPU Temp (°C)
  - `0x0201` = CPU Fan RPM
  - `0x0301` = System Temp (°C)
  - `0x0601` = GPU Fan RPM
  - `0x0A01` = GPU Temp (°C) — reads EC directly without waking sleeping dGPU (Optimus D3cold)

## Shared Paths & IPC
- Data dir: `C:\ProgramData\aeris-fan\` (`config.toml`, `state.json`)
- Named Pipe: `\\.\pipe\aeris-fan` (newline-delimited JSON: `IpcRequest` -> `IpcResponse`)

## Build & Test
```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test --workspace
cargo build --release
```

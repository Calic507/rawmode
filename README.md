# RawMode — Cross-Platform Gaming & Raw-Power Profile Manager (Rust)

Ultra-lightweight pure-Rust desktop app (`eframe` / `egui`) that switches your PC between **Raw Gaming**, **Dev / Work**, and **Quiet / Chill** profiles with ~15 MB RAM overhead—native on both **Linux** and **Windows**.

## Features
- **3 Instant Profiles:**
  - **Raw Gaming:** Switches power plan to Ultimate Performance (Windows) / Performance (Linux), enables 1ms timer resolution (Windows), maxes NBFC fan & disables GNOME animations (Linux), boosts watchlisted games to `HIGH` priority, throttles configured background bloat, and optionally pauses Docker containers.
  - **Dev / Work:** Balanced power plan, resumes paused Docker containers, restores process priorities & default timer.
  - **Quiet / Chill:** Power Saver mode + Auto quiet fan curve.
- **Auto-Game Detection:** Watches running processes every 1.5s; automatically activates Raw Gaming when a game launches and restores your previous profile when it exits.
- **Live Telemetry & Process Killer:** Real-time CPU/RAM sparklines, CPU clock & temperature pill, NBFC 50–100% fan slider on Linux, and a 1-click Boost / Throttle / Kill process table.
- **100% Anti-Cheat Safe:** Uses OS-level scheduling (`SetPriorityClass`, `powercfg`, `timeBeginPeriod`, `powerprofilesctl`, `nbfc`, `renice`/`ionice`)—never injects into game memory.

## Build & Run

### On Linux (Debian / Ubuntu / Arch / Fedora)
```bash
cargo run --release
```

### On Windows PC
1. Install Rust from https://rustup.rs (select default MSVC toolchain).
2. Inside this folder, run:
```powershell
cargo build --release
```
3. Your standalone executable is created at `target\release\rawmode.exe` (run as Administrator if you want to boost elevated anti-cheat/admin processes).

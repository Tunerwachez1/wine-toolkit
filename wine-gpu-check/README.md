# wine-gpu-check

A Rust 2024 diagnostic for Windows GPU APIs under Wine/Proton. `serde_json` is the only Rust dependency; all Windows, COM, NVAPI, and NVML calls use FFI. The program only reads telemetry. Each API component runs in a child process so an API crash does not end the other components.

## Current findings

The baseline `wine-run` reports showed NVAPI error `-3` for temperature, clocks, utilization, and tachometer on x86 and x64. The installed Proton placed the Wine-NVML Unixlib directory in `WINEDLLPATH` but did not stage `nvml.dll` in the prefix. DXVK-NVAPI loads that DLL by name. An isolated Proton patch that stages the PE DLL restored x64 telemetry. An experimental x86 Wine-NVML build restored the same telemetry in the isolated 32-bit Wine path. No installed Proton or `/wine` files were changed.

The full analysis, source links, test matrix, patch scope, and rollback instructions are in [compat/REPORT.md](compat/REPORT.md). The two Proton patches are [x64 staging](compat/proton-cachyos-nvml-x64.patch) and [optional x86 staging](compat/proton-cachyos-nvml-x86-experimental.patch). The x86 package and its Fish build script are in `compat/wine-nvml-x86/`.

## Project layout

- `src/win.rs`: Wine version, process architecture, WoW64, DLL loading, paths, and Win32 errors.
- `src/nvapi.rs`: official NVAPI QueryInterface IDs and versioned structures, GPU identity, PCI, VRAM, and sensors.
- `src/nvml.rs`: dynamic NVML loading, identity, PCI, sensors, and shutdown.
- `src/dx.rs`: DXGI, D3D11, D3D12, and feature levels.
- `src/wmi.rs`: COM/WQL checks for five Win32 classes, with typed `AdapterRAM` decoding.
- `src/main.rs`: child process isolation and text/JSON reports.
- `src/bin/compare.rs`: compare x86/x64 reports with a Linux `nvidia-smi` snapshot.
- `src/bin/compare_changes.rs`: compare before/after reports for both architectures.

## Build

Fish commands for a system with `rustup` and MinGW GCC:

```fish
sudo pacman -S mingw-w64-gcc
rustup default stable
rustup target add i686-pc-windows-gnu x86_64-pc-windows-gnu
cd /home/tim/Projects/wine-gpu-check
cargo fmt --check
cargo check
cargo build --release --bin wine-gpu-check --target i686-pc-windows-gnu
cargo build --release --bin wine-gpu-check --target x86_64-pc-windows-gnu
cargo build --release --bin compare_changes
cp target/i686-pc-windows-gnu/release/wine-gpu-check.exe wine-gpu-check-x86.exe
cp target/x86_64-pc-windows-gnu/release/wine-gpu-check.exe wine-gpu-check-x64.exe
```

This workspace could not install MinGW GCC system-wide. Its verified PE builds used local LLVM-MinGW 20261117, `rustup` Windows targets, and extracted GCC runtime archives. `.cargo/config.toml` is set for ordinary system MinGW GCC so the project remains portable.

## Run and compare

```fish
/home/tim/.local/bin/wine-run /home/tim/Projects/wine-gpu-check/wine-gpu-check-x86.exe
/home/tim/.local/bin/wine-run /home/tim/Projects/wine-gpu-check/wine-gpu-check-x64.exe
cargo run --release --bin compare_changes -- before-x86.json before-x64.json after-x86.json after-x64.json
```

`wine-run` prints launcher lines before JSON; the supplied report files contain clean JSON. `--child nvapi`, `--child nvml`, `--child dx`, `--child wmi`, and `--child wine` run individual probes. `--json` emits structured data. The x64 NVML probe also tries the installed DLL by absolute path if normal name lookup fails, solely to distinguish search-path failure from unsupported NVML; the isolated fixed setup passes normal name lookup.

Statuses: `PASS`, `FAIL`, `UNSUPPORTED`, `MISSING_DLL`, `MISSING_SYMBOL`, `INVALID_DATA`, and `SKIPPED`. Original Win32, HRESULT, NVAPI, and NVML codes remain in the `code` field. Missing values remain `null`.

## Important limits

The experimental x86 Wine-NVML pair uses the existing 32-bit Unixlib runtime and the host's 32-bit NVIDIA library. Upstream Wine-NVML does not support x86 as a product configuration because some Windows applications may enter unexpected NVML paths. Its Proton staging patch requires `PROTON_NVIDIA_NVML_X86=1` and the x86 bundle. We verified diagnostic APIs, not application-level DLSS, Reflex, or game behavior. No DXVK-NVAPI functions, IDs, or DLLs were changed.

`Win32_VideoController.AdapterRAM` is a Windows-defined `uint32` property. On an 8 GiB GPU it wraps at 4 GiB; WMI carries the value in `VT_I4`, which can look negative if decoded as signed. The utility now records the raw signed bits and the correct unsigned value. Use DXGI/NVML for full VRAM capacity.

mod locking;
mod provision;

use std::{
    env,
    path::PathBuf,
    process::{Command, ExitCode},
};
fn main() -> ExitCode {
    let home = match env::var_os("HOME") {
        Some(h) => PathBuf::from(h),
        None => {
            eprintln!("HOME is unset");
            return ExitCode::FAILURE;
        }
    };
    let runtime = env::var_os("WINE_CACHYOS_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            home.join(".local/share/wine-cachyos-standalone/releases/11.0-20261015-nvidia")
        });
    let prefix = env::var_os("WINEPREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share/wine-cachyos-standalone/prefix"));
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.is_empty() || args[0] == "--help" {
        println!(
            "wine-cachyos-standalone EXE [args...]\nDirect Wine launch without Steam, Proton scripts or containers.\nCommands: prepare [--nvml-x86], rollback, EXE [args...]\nWINE_CACHYOS_RUNTIME selects the runtime; WINEPREFIX selects an isolated prefix.\nExisting production prefixes are deliberately rejected in this research build."
        );
        return ExitCode::SUCCESS;
    }
    let prefix = match locking::canonical_destination(&prefix) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("prefix: {e}");
            return ExitCode::FAILURE;
        }
    };
    let resolved = prefix.clone();
    let protected = [PathBuf::from("/wine"), home.join(".wine")];
    if protected
        .iter()
        .any(|p| resolved == p.canonicalize().unwrap_or(p.clone()))
    {
        eprintln!(
            "Refusing production prefix {}; use an isolated WINEPREFIX",
            prefix.display()
        );
        return ExitCode::FAILURE;
    }
    let maintenance = args[0] == "prepare" || args[0] == "rollback";
    let _lock = match locking::acquire(&prefix, maintenance) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if maintenance {
        match locking::external_users(&prefix) {
            Ok(p) if p.is_empty() => {}
            Ok(p) => {
                eprintln!("Prefix in use by PIDs {p:?}; maintenance refused");
                return ExitCode::FAILURE;
            }
            Err(e) => {
                eprintln!("Cannot inspect prefix users: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    if let Ok(marker) = std::fs::read_to_string(prefix.join(".standalone-runtime"))
        && marker.lines().next()
            != runtime
                .canonicalize()
                .ok()
                .as_deref()
                .and_then(|p| p.to_str())
    {
        eprintln!("Prefix belongs to another runtime");
        return ExitCode::FAILURE;
    }
    if args[0] == "prepare" {
        return match provision::prepare(&runtime, &prefix, args.iter().any(|a| a == "--nvml-x86")) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("prepare: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args[0] == "rollback" {
        if !prefix.join(".standalone-runtime").exists() {
            eprintln!("Unmanaged prefix: rollback refused");
            return ExitCode::FAILURE;
        }
        return match provision::rollback(&prefix) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("rollback: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if prefix.join(".standalone-transaction").exists() {
        eprintln!("Incomplete prefix preparation");
        return ExitCode::FAILURE;
    }
    let paths = format!(
        "{}:{}",
        runtime.join("lib/wine").display(),
        runtime.join("lib/wine/nvidia-libs/nvml/wine").display()
    );
    let mut cmd = Command::new(runtime.join("bin/wine"));
    cmd.env("PROTON_DISABLE_LSTEAMCLIENT", "1").env("DXVK_ENABLE_NVAPI", "1").env(
        "WINEDLLOVERRIDES",
        env::var("WINEDLLOVERRIDES").unwrap_or_else(|_| {
            "nvapi,nvapi64,dxgi,d3d9,d3d10core,d3d11,d3d12,d3d12core,steam_api,steam_api64=n,b".into()
        }),
    );
    let mut ld = vec![
        runtime.join("lib/x86_64-linux-gnu"),
        runtime.join("lib/wine/x86_64-unix"),
    ];
    if let Some(paths) = env::var_os("LD_LIBRARY_PATH") {
        ld.extend(env::split_paths(&paths));
    }
    match env::join_paths(ld) {
        Ok(paths) => {
            cmd.env("LD_LIBRARY_PATH", paths);
        }
        Err(e) => {
            eprintln!("Invalid library path: {e}");
            return ExitCode::FAILURE;
        }
    }
    cmd.args(args)
        .env("WINEPREFIX", &prefix)
        .env("WINEDLLPATH", paths);
    for key in [
        "WINESERVERSOCKET",
        "WINELOADERNOEXEC",
        "WINEPRELOADRESERVE",
        "STEAM_COMPAT_DATA_PATH",
        "STEAM_COMPAT_CLIENT_INSTALL_PATH",
        "SteamAppId",
        "SteamGameId",
        "STEAM_RUNTIME",
    ] {
        cmd.env_remove(key);
    }
    let status = match cmd.status() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Wine launch failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Keep the shared lease until descendants have exited, including detached launchers.
    let wait = Command::new(runtime.join("bin/wineserver"))
        .arg("-w")
        .env("WINEPREFIX", &prefix)
        .status();
    if !matches!(wait,Ok(s) if s.success()) {
        eprintln!("WineServer wait failed");
        return ExitCode::FAILURE;
    }
    ExitCode::from(status.code().unwrap_or(1) as u8)
}

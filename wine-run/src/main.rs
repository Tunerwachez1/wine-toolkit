use std::{
    env, fs, io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

// Configuration

const VERSION: &str = "1.2.0";

const PREFIX: &str = "/wine";

const ORIGINAL_PROTON: &str = "/usr/share/steam/compatibilitytools.d/proton-cachyos-slr";

const COLD_VERB: &str = "waitforexitandrun";

const WARM_VERB: &str = "runinprefix";

// Steam Runtime directory

fn selected_proton() -> io::Result<PathBuf> {
    let value = env::var("WINE_RUN_PROTON").unwrap_or(wine_runtime_core::settings()?.proton);
    let path = match value.as_str() {
        "original" => PathBuf::from(ORIGINAL_PROTON),
        "custom" => {
            PathBuf::from(env::var_os("HOME").ok_or_else(|| io::Error::other("HOME missing"))?)
                .join(".local/share/steam/compatibilitytools.d/proton-cachyos-slr-custom")
        }
        _ => PathBuf::from(value),
    };
    path.canonicalize()
}

fn prefix() -> PathBuf {
    env::var_os("WINE_RUN_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(PREFIX))
}
fn bus_name() -> io::Result<String> {
    wine_runtime_core::bus(&prefix())
}
fn settings_x86() -> io::Result<bool> {
    let defaults = wine_runtime_core::settings()?;
    let value = env::var("WINE_RUN_NVML_X86").unwrap_or_else(|_| {
        if defaults.nvml_x86 {
            "1".into()
        } else {
            "0".into()
        }
    });
    match value.as_str() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(io::Error::other("WINE_RUN_NVML_X86 must be 0 or 1")),
    }
}

fn runtime_dir() -> io::Result<PathBuf> {
    let home = env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;

    let data = env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(home).join(".local/share"));

    Ok(data.join("umu/steamrt4"))
}

// Validate required paths

fn validate(path: &Path) -> io::Result<()> {
    if path.exists() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Not found: {}", path.display()),
        ))
    }
}

// Check container directly through D-Bus

fn container_exists() -> io::Result<bool> {
    wine_runtime_core::active_bus(&bus_name()?)
}

// Configure Proton environment

fn configure(
    command: &mut Command,
    runtime: &Path,
    executable: &Path,
    verb: &str,
) -> io::Result<()> {
    let install_dir = executable.parent().unwrap_or(Path::new(PREFIX));

    let selected = selected_proton()?;
    let tool_paths = format!("{}:{}", selected.display(), runtime.display());

    let mut libraries = vec![
        install_dir.to_path_buf(),
        PathBuf::from("/usr/lib"),
        PathBuf::from("/usr/lib32"),
        PathBuf::from("/usr/lib/libfakeroot"),
    ];

    if let Some(paths) = env::var_os("LD_LIBRARY_PATH") {
        libraries.extend(env::split_paths(&paths));
    }

    libraries.sort();
    libraries.dedup();

    let library_path = env::join_paths(libraries).map_err(io::Error::other)?;

    let invocation = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .replace('-', "");

    command
        .env("WINEPREFIX", prefix())
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PROTONPATH", &selected)
        .env("PROTON_VERB", verb)
        .env("PROTON_ENABLE_WAYLAND", "0")
        .env("GAMEID", "0")
        .env("SteamAppId", "0")
        .env("SteamGameId", "0")
        .env("UMU_ID", "0")
        .env("UMU_CONTAINER_NSENTER", "1")
        .env("UMU_INVOCATION_ID", invocation)
        .env("RUNTIMEPATH", runtime)
        .env(
            "STEAM_COMPAT_APP_ID",
            bus_name()?.trim_start_matches("com.steampowered.App"),
        )
        .env("STEAM_COMPAT_DATA_PATH", prefix())
        .env("STEAM_COMPAT_SHADER_PATH", prefix().join("shadercache"))
        .env("STEAM_COMPAT_INSTALL_PATH", install_dir)
        .env("STEAM_COMPAT_TOOL_PATHS", tool_paths)
        .env("STEAM_COMPAT_MOUNTS", runtime)
        .env("STEAM_COMPAT_LIBRARY_PATHS", "")
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", "")
        .env("STEAM_COMPAT_LAUNCHER_SERVICE", "proton")
        .env("STEAM_RUNTIME_LIBRARY_PATH", library_path)
        .env("PRESSURE_VESSEL_FILESYSTEMS_RW", prefix())
        .env("PROTON_CRASH_REPORT_DIR", "/tmp/umu_crashreports")
        .env("FONTCONFIG_PATH", "")
        .env("EXE", executable)
        .current_dir(install_dir);

    let nvml = selected.join(if settings_x86()? {
        "files/lib/wine/nvidia-libs/nvml/wine"
    } else {
        "files/lib/wine/nvidia-libs/nvml/wine64"
    });
    let mut dllpaths = vec![nvml];
    if let Some(existing) = env::var_os("WINEDLLPATH") {
        dllpaths.extend(env::split_paths(&existing));
    }
    command.env(
        "WINEDLLPATH",
        env::join_paths(dllpaths).map_err(io::Error::other)?,
    );
    command.env("PROTON_NVIDIA_NVML", "1");
    command.env(
        "PROTON_NVIDIA_NVML_X86",
        if settings_x86()? { "1" } else { "0" },
    );
    Ok(())
}

// Display current container status

fn print_status() -> io::Result<()> {
    println!("wine-run {VERSION}");
    println!("Wine prefix: {}", prefix().display());
    println!("Proton: {}", selected_proton()?.display());
    println!("D-Bus: {}", bus_name()?);

    if container_exists()? {
        println!("Container: ACTIVE");
    } else {
        println!("Container: NOT RUNNING");
    }

    Ok(())
}

// Help

fn print_help() {
    println!(
        "wine-run {VERSION}\n\
         \n\
         Usage:\n\
         wine-run <file.exe> [arguments]\n\
         wine-run --status\n\
         wine-run --version\n\
         wine-run --help\n\
         WINE_RUN_PROTON=original|custom|/absolute/path\n\
         WINE_RUN_NVML_X86=0|1"
    );
}

// Application launcher

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);

    let input = args
        .next()
        .ok_or_else(|| io::Error::other("Usage: wine-run <file.exe> [arguments]"))?;

    if input == "--startup-guard" {
        let name = args
            .next()
            .ok_or_else(|| io::Error::other("Missing bus name"))?;
        return wine_runtime_core::run(
            Command::new("gdbus")
                .args(["wait", "--session", "--timeout=60"])
                .arg(name)
                .stdin(std::process::Stdio::null()),
        );
    }

    if input == "--version" || input == "-V" {
        println!("wine-run {VERSION}");
        return Ok(());
    }

    if input == "--help" || input == "-h" {
        print_help();
        return Ok(());
    }

    if input == "--status" {
        return print_status();
    }

    let executable = std::path::absolute(input)?;

    if !executable.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Executable not found: {}", executable.display()),
        ));
    }

    let runtime = runtime_dir()?;

    let selected = selected_proton()?;
    let startup_lock = wine_runtime_core::lock(&prefix())?;
    wine_runtime_core::check_runtime(&prefix(), &selected)?;
    let active = container_exists()?;
    let wanted = wine_runtime_core::Owner {
        proton: selected.clone(),
        nvml_x86: settings_x86()?,
    };
    if active {
        match wine_runtime_core::owner(&prefix())? {
            Some(owner) if owner == wanted => {}
            _ => {
                return Err(io::Error::other(
                    "Active container has different or unknown launch settings; stop it before changing Proton or NVML mode",
                ));
            }
        }
    } else {
        if !wine_runtime_core::prefix_processes(&prefix())?.is_empty() {
            return Err(io::Error::other(
                "Wine processes remain without a shared container; stop this prefix before cold launch",
            ));
        }
        wine_runtime_core::configure_x86(&prefix(), &selected, wanted.nvml_x86)?;
        wine_runtime_core::write_owner(&prefix(), &wanted)?;
    }
    let proton = selected.join("proton");

    let entry = runtime.join("umu");

    let shim = runtime
        .parent()
        .ok_or_else(|| io::Error::other("Invalid runtime path"))?
        .join("umu-shim");

    let client = runtime.join("pressure-vessel/bin/steam-runtime-launch-client");

    validate(&prefix())?;
    validate(&prefix().join("pfx"))?;
    validate(&proton)?;
    validate(&entry)?;
    validate(&shim)?;
    validate(&client)?;

    fs::create_dir_all(prefix().join("shadercache"))?;

    let mut command;
    let verb;

    // Reuse an existing container

    if active {
        verb = WARM_VERB;

        eprintln!("wine-run: Reusing existing container");

        command = Command::new(&client);

        command
            .arg(format!("--bus-name={}", bus_name()?))
            .arg("--")
            .arg(&proton)
            .arg(verb);

    // Create the first container
    } else {
        verb = COLD_VERB;

        eprintln!("wine-run: Starting new container");

        command = Command::new(&entry);

        command
            .arg(format!("--verb={verb}"))
            .arg("--")
            .arg(&shim)
            .arg(&proton)
            .arg(verb);
    }

    configure(&mut command, &runtime, &executable, verb)?;

    eprintln!("wine-run: Proton verb: {verb}");

    eprintln!("wine-run: Executable: {}", executable.display());

    if executable
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        command.args(["start", "/unix"]).arg(&executable).args(args);
    } else {
        command.arg(&executable).args(args);
    }
    if active {
        drop(startup_lock);
        return Err(command.exec());
    }
    // A separate Rust guard owns the same kernel lock while waiting for the
    // readiness event. It survives launcher death and releases at name ownership,
    // rather than keeping the lock for the lifetime of the Windows application.
    let mut guard = Command::new(env::current_exe()?)
        .arg("--startup-guard")
        .arg(bus_name()?)
        .stdin(std::process::Stdio::from(startup_lock.try_clone()?))
        .spawn()?;
    let child = command.spawn();
    drop(startup_lock);
    match child {
        Ok(mut child) => {
            let status = child.wait()?;
            if !status.success() {
                return Err(io::Error::other(format!("Launcher exited: {status}")));
            }
            Ok(())
        }
        Err(error) => {
            let _ = guard.kill();
            let _ = guard.wait();
            Err(error)
        }
    }
}

// Entry point

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            eprintln!("wine-run: {error}");

            ExitCode::FAILURE
        }
    }
}

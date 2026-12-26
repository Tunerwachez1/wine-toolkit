use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use icoextract_rs::{IconExtractor, IconSelector};
use image::ImageFormat;
use lnk::{ShellLink, encoding::WINDOWS_1252};

// Configuration

const PREFIX: &str = "/wine";

const WINE_RUN: &str = "/home/tim/.local/bin/wine-run";

const SYNC_INTERVAL: u64 = 30;

const SHORTCUT_PREFIX: &str = "wine-rust-";

// Generate stable shortcut ID

fn shortcut_id(path: &Path) -> String {
    let mut hash = 0xcbf29ce484222325u64;

    for byte in path.as_os_str().as_encoded_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }

    format!("{SHORTCUT_PREFIX}{hash:016x}")
}

// Escape desktop entry values

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', " ")
        .replace('\r', " ")
        .replace('\t', " ")
}

fn quote(value: &str) -> String {
    let mut result = String::new();

    for c in value.chars() {
        match c {
            '%' => result.push_str("%%"),

            '\\' | '"' | '$' | '`' => {
                result.push('\\');
                result.push(c);
            }

            _ => result.push(c),
        }
    }

    format!("\"{}\"", escape(&result))
}

// Linux application data directory

fn data_dir() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("XDG_DATA_HOME") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }

    let home = env::var_os("HOME")
        .ok_or_else(|| {
            io::Error::other("HOME is not set")
        })?;

    Ok(PathBuf::from(home).join(".local/share"))
}

// Convert Windows paths to Linux paths

fn windows_path(value: &str) -> Option<PathBuf> {
    let value = value.replace('\\', "/");

    let (drive, rest) = value.split_once(':')?;

    if !drive.eq_ignore_ascii_case("c") {
        return None;
    }

    let root = Path::new(PREFIX)
        .join("drive_c")
        .canonicalize()
        .ok()?;

    let path = root
        .join(rest.trim_start_matches('/'))
        .canonicalize()
        .ok()?;

    if path.starts_with(&root) && path.is_file() {
        Some(path)
    } else {
        None
    }
}

// Extract original Windows application icon

fn extract_icon(link: &Path, output: &Path) -> Option<()> {
    let shortcut =
        ShellLink::open(link, WINDOWS_1252).ok()?;

    let candidates = [
        shortcut.string_data().icon_location().clone(),
        shortcut.link_target(),
    ];

    for candidate in candidates.into_iter().flatten() {
        let Some(source) = windows_path(&candidate) else {
            continue;
        };

        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let bytes = match extension.as_str() {
            "ico" => fs::read(&source).ok(),

            "exe" | "dll" => {
                IconExtractor::from_path(&source)
                    .ok()
                    .and_then(|exe| {
                        exe.get_icon(IconSelector::Index(0))
                            .ok()
                    })
                    .and_then(|icon| {
                        icon.to_ico_bytes().ok()
                    })
            }

            _ => None,
        };

        let Some(bytes) = bytes else {
            continue;
        };

        let Ok(image) = image::load_from_memory_with_format(
            &bytes,
            ImageFormat::Ico,
        ) else {
            continue;
        };

        if image.save(output).is_ok() {
            return Some(());
        }
    }

    None
}

// Find Windows desktop shortcuts

fn find_shortcuts() -> io::Result<Vec<PathBuf>> {
    let users = Path::new(PREFIX)
        .join("drive_c/users");

    let mut shortcuts = HashSet::new();

    for user in fs::read_dir(users)? {
        let desktop = user?.path().join("Desktop");

        let entries = match fs::read_dir(&desktop) {
            Ok(entries) => entries,

            Err(error)
                if error.kind() == io::ErrorKind::NotFound =>
            {
                continue;
            }

            Err(error) => return Err(error),
        };

        for entry in entries {
            let path = entry?.path();

            let is_shortcut = path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    s.eq_ignore_ascii_case("lnk")
                });

            if path.is_file() && is_shortcut {
                match path.canonicalize() {
                    Ok(path) => {
                        shortcuts.insert(path);
                    }

                    Err(error) => {
                        eprintln!(
                            "Cannot read {}: {error}",
                            path.display()
                        );
                    }
                }
            }
        }
    }

    let mut result: Vec<_> =
        shortcuts.into_iter().collect();

    result.sort();

    Ok(result)
}

// Launch application through wine-run

fn launch(id: &str) -> io::Result<()> {
    let link = find_shortcuts()?
        .into_iter()
        .find(|path| shortcut_id(path) == id)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Windows shortcut not found",
            )
        })?;

    let start = [
        "/wine/drive_c/windows/command/start.exe",
        "/wine/drive_c/windows/system32/start.exe",
    ]
    .into_iter()
    .find(|path| Path::new(path).is_file())
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "start.exe not found",
        )
    })?;

    println!("Launching: {}", link.display());

    if !Path::new(WINE_RUN).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("wine-run not found: {WINE_RUN}"),
        ));
    }

    let status = Command::new(WINE_RUN)
        .arg(start)
        .arg("/unix")
        .arg(&link)
        .status()?;

    if !status.success() {
        return Err(io::Error::other(
            format!("wine-run exited with {status}")
        ));
    }

    Ok(())
}

// Check whether an icon needs updating

fn icon_needs_update(link: &Path, icon: &Path) -> bool {
    if !icon.is_file() {
        return true;
    }

    let link_time = fs::metadata(link)
        .and_then(|meta| meta.modified());

    let icon_time = fs::metadata(icon)
        .and_then(|meta| meta.modified());

    match (link_time, icon_time) {
        (Ok(link_time), Ok(icon_time)) => {
            link_time > icon_time
        }

        _ => true,
    }
}

// Synchronize Windows shortcuts with Linux

fn sync(verbose: bool) -> io::Result<()> {
    let data = data_dir()?;

    let apps = data.join("applications");
    let icons = data.join("wine-shortcut-icons");

    let executable = env::current_exe()?;

    fs::create_dir_all(&apps)?;
    fs::create_dir_all(&icons)?;

    let shortcuts = find_shortcuts()?;

    let mut active = HashSet::new();

    let mut added = 0;
    let mut removed = 0;

    for link in shortcuts {
        let id = shortcut_id(&link);

        let entry = apps.join(format!("{id}.desktop"));
        let png = icons.join(format!("{id}.png"));

        active.insert(id.clone());

        let name = link
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();

        if icon_needs_update(&link, &png) {
            extract_icon(&link, &png);
        }

        let icon = if png.is_file() {
            png.to_string_lossy().into_owned()
        } else {
            "application-x-ms-dos-executable".to_owned()
        };

        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Version=1.0\n\
             Name={}\n\
             Comment=Windows application via Proton\n\
             Exec={} --launch {}\n\
             Icon={}\n\
             Terminal=false\n\
             Categories=Utility;\n\
             StartupNotify=false\n",
            escape(&name),
            quote(&executable.to_string_lossy()),
            id,
            escape(&icon)
        );

        if fs::read_to_string(&entry).ok().as_deref()
            != Some(content.as_str())
        {
            let temporary =
                apps.join(format!("{id}.tmp"));

            fs::write(&temporary, content)?;

            fs::rename(&temporary, &entry)?;

            added += 1;

            println!("Added or updated: {name}");
        }
    }

    // Remove obsolete desktop entries

    for entry in fs::read_dir(&apps)? {
        let path = entry?.path();

        if path.extension().and_then(|s| s.to_str())
            != Some("desktop")
        {
            continue;
        }

        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
        else {
            continue;
        };

        if id.starts_with(SHORTCUT_PREFIX)
            && !active.contains(id)
        {
            fs::remove_file(&path)?;

            let _ = fs::remove_file(
                icons.join(format!("{id}.png"))
            );

            removed += 1;

            println!("Removed: {id}");
        }
    }

    if verbose || added > 0 || removed > 0 {
        println!(
            "Synchronized {} shortcuts | Updated: {} | Removed: {}",
            active.len(),
            added,
            removed
        );
    }

    Ok(())
}

// Prevent multiple instances

fn acquire_lock() -> io::Result<Option<fs::File>> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| {
            io::Error::other(
                "XDG_RUNTIME_DIR is not set"
            )
        })?;

    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(runtime.join("wine-shortcuts.lock"))?;

    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),

        Err(fs::TryLockError::WouldBlock) => {
            println!("wine-shortcuts is already running");
            Ok(None)
        }

        Err(fs::TryLockError::Error(error)) => {
            Err(error)
        }
    }
}

// Synchronization daemon

fn run_sync(watch: bool) -> io::Result<()> {
    let Some(_lock) = acquire_lock()? else {
        return Ok(());
    };

    if !watch {
        return sync(true);
    }

    println!("wine-shortcuts daemon started");
    println!("Wine prefix: {PREFIX}");
    println!("Launcher: {WINE_RUN}");
    println!("Sync interval: {SYNC_INTERVAL} seconds");

    let mut first_run = true;

    loop {
        if let Err(error) = sync(first_run) {
            eprintln!("Synchronization error: {error}");
        }

        first_run = false;

        thread::sleep(
            Duration::from_secs(SYNC_INTERVAL)
        );
    }
}

// Help

fn print_help() {
    println!(
        "wine-shortcuts 2.1.1\n\
         \n\
         Usage:\n\
         wine-shortcuts          Synchronize shortcuts once\n\
         wine-shortcuts --watch  Run background synchronization\n\
         wine-shortcuts --launch ID\n\
         wine-shortcuts --help\n\
         wine-shortcuts --version"
    );
}

// Entry point

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();

    match args.as_slice() {
        [_] => run_sync(false),

        [_, flag] if flag == "--watch" => {
            run_sync(true)
        }

        [_, flag, id] if flag == "--launch" => {
            launch(id)
        }

        [_, flag] if flag == "--help" || flag == "-h" => {
            print_help();
            Ok(())
        }

        [_, flag] if flag == "--version" || flag == "-V" => {
            println!("wine-shortcuts 2.1.1");
            Ok(())
        }

        _ => {
            print_help();

            Err(io::Error::other(
                "Invalid arguments"
            ))
        }
    }
}

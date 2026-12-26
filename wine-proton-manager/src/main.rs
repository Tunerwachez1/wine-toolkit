use serde_json::{Value, json};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};
use wine_runtime_core as core;
fn source() -> PathBuf {
    env::var_os("WINE_MANAGER_SOURCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from("/usr/share/steam/compatibilitytools.d/proton-cachyos-slr")
        })
}
fn custom() -> PathBuf {
    env::var_os("WINE_MANAGER_CUSTOM")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            core::home().join(".local/share/steam/compatibilitytools.d/proton-cachyos-slr-custom")
        })
}
fn project() -> PathBuf {
    env::var_os("WINE_GPU_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| core::home().join("Projects/wine-gpu-check"))
}
fn prefix() -> PathBuf {
    env::var_os("WINE_MANAGER_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/wine"))
}
fn stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .to_string()
}
fn log(s: &str) -> io::Result<()> {
    writeln!(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(core::state_dir()?.join("operations.log"))?,
        "{} {}",
        stamp(),
        s
    )
}
fn unused(tool: &Path) -> io::Result<()> {
    let root = tool.canonicalize()?;
    for e in fs::read_dir("/proc")? {
        let e = e?;
        if let Ok(exe) = fs::read_link(e.path().join("exe")) {
            let exe = exe
                .strip_prefix("/run/host")
                .map(|p| Path::new("/").join(p))
                .unwrap_or(exe);
            if exe.starts_with(&root) {
                return Err(io::Error::other(format!(
                    "Proton is in use: {}",
                    root.display()
                )));
            }
        }
    }
    Ok(())
}
fn patch(tree: &Path, file: &Path, dry: bool) -> io::Result<()> {
    let input = fs::File::open(file)?;
    let mut c = Command::new("patch");
    c.args(["--batch", "--forward", "-p1", "-d"]).arg(tree);
    if dry {
        c.arg("--dry-run");
    }
    core::run(c.stdin(input))
}
fn inventory(
    tree: &Path,
    dir: &Path,
    entries: &mut serde_json::Map<String, Value>,
) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        let rel = path
            .strip_prefix(tree)
            .map_err(io::Error::other)?
            .to_str()
            .ok_or_else(|| io::Error::other("Non-UTF-8 inventory path"))?
            .to_owned();
        if rel == "CUSTOM_MANIFEST.json" {
            continue;
        }
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&path)?;
            let target = target
                .to_str()
                .ok_or_else(|| io::Error::other("Non-UTF-8 symlink target"))?;
            entries.insert(rel, json!({"symlink":target}));
        } else if meta.is_dir() {
            inventory(tree, &path, entries)?;
        } else if meta.is_file() {
            entries.insert(rel, json!({"sha256":core::hash(&path)?}));
        } else {
            return Err(io::Error::other(format!("Unsupported file type: {rel}")));
        }
    }
    Ok(())
}
fn manifest(tree: &Path) -> io::Result<Value> {
    let mut entries = serde_json::Map::new();
    inventory(tree, tree, &mut entries)?;
    Ok(json!({"upstream_version":fs::read_to_string(source().join("version"))?,"files":entries}))
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn normalized_entry(entry: &Value) -> io::Result<Value> {
    // Older manifests accepted a bare SHA-256 string.
    if let Some(hash) = entry.as_str()
        && valid_digest(hash)
    {
        return Ok(json!({"sha256":hash.to_ascii_lowercase()}));
    }
    if let Some(obj) = entry.as_object()
        && obj.len() == 1
    {
        if let Some(hash) = obj.get("sha256").and_then(Value::as_str)
            && valid_digest(hash)
        {
            return Ok(json!({"sha256":hash.to_ascii_lowercase()}));
        }
        if let Some(target) = obj.get("symlink").and_then(Value::as_str)
            && !target.is_empty()
            && !target.contains('\0')
        {
            return Ok(json!({"symlink":target}));
        }
    }
    Err(io::Error::other("Invalid manifest entry"))
}
fn integrity(tree: &Path) -> io::Result<()> {
    let manifest_path = tree.join("CUSTOM_MANIFEST.json");
    let meta = fs::symlink_metadata(&manifest_path)
        .map_err(|e| io::Error::new(e.kind(), format!("Required integrity manifest: {e}")))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(io::Error::other(
            "Integrity manifest must be a regular file",
        ));
    }
    let v: Value = serde_json::from_slice(&fs::read(&manifest_path)?)
        .map_err(|e| io::Error::other(format!("Invalid integrity manifest: {e}")))?;
    let expected = v["files"]
        .as_object()
        .ok_or_else(|| io::Error::other("Invalid manifest: files must be an object"))?;
    if expected.is_empty() {
        return Err(io::Error::other("Integrity manifest is empty"));
    }
    let mut actual = serde_json::Map::new();
    inventory(tree, tree, &mut actual)?;
    for (name, entry) in expected {
        // Keys are compared with the inventory; never open a path from the manifest.
        if name.is_empty()
            || name == "CUSTOM_MANIFEST.json"
            || name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
            || name.contains('\0')
        {
            return Err(io::Error::other(format!("Invalid manifest path: {name}")));
        }
        let want = normalized_entry(entry).map_err(|e| io::Error::other(format!("{e}: {name}")))?;
        match actual.get(name) {
            None => return Err(io::Error::other(format!("Missing file: {name}"))),
            Some(found) if found != &want => {
                return Err(io::Error::other(format!("Integrity mismatch: {name}")));
            }
            Some(_) => {}
        }
    }
    for name in actual.keys() {
        if !expected.contains_key(name) {
            return Err(io::Error::other(format!("Unexpected file: {name}")));
        }
    }
    Ok(())
}
fn previous_file() -> io::Result<PathBuf> {
    Ok(core::state_dir()?.join(format!(
        "previous-{}",
        core::digest(custom().as_os_str().as_encoded_bytes())
    )))
}
fn wine(tool: &Path, pfx: &Path) -> Command {
    let mut c = Command::new(tool.join("files/bin/wine"));
    c.env("WINEPREFIX", pfx)
        .env(
            "WINEDLLPATH",
            format!(
                "{}:{}",
                tool.join("files/lib/wine/nvidia-libs/nvml/wine").display(),
                tool.join("files/lib/wine").display()
            ),
        )
        .env(
            "WINEDLLOVERRIDES",
            "nvapi,nvapi64,dxgi,d3d11,d3d12,d3d12core=n,b",
        )
        .env("DXVK_ENABLE_NVAPI", "1")
        .env("PROTON_ENABLE_WAYLAND", "0")
        .env("WINEDEBUG", "-all")
        .env("FONTCONFIG_PATH", "");
    c
}
fn verify(tool: &Path) -> io::Result<PathBuf> {
    unused(tool)?;
    let root = core::state_dir()?.join(format!("verify-{}", stamp()));
    fs::create_dir_all(&root)?;
    let pfx = root.join("prefix");
    core::run(wine(tool, &pfx).args(["wineboot", "-u"]))?;
    for (arch, dst) in [("x86_64", "system32"), ("i386", "syswow64")] {
        let dest = pfx.join("drive_c/windows").join(dst);
        for (dir, names) in [
            (
                "nvapi",
                vec![if arch == "i386" {
                    "nvapi.dll"
                } else {
                    "nvapi64.dll"
                }],
            ),
            ("dxvk", vec!["dxgi.dll", "d3d11.dll"]),
            ("vkd3d-proton", vec!["d3d12.dll", "d3d12core.dll"]),
            ("nvidia-libs/nvml/wine", vec!["nvml.dll"]),
        ] {
            for name in names {
                fs::copy(
                    tool.join(format!("files/lib/wine/{dir}/{arch}-windows/{name}")),
                    dest.join(name),
                )?;
            }
        }
    }
    let result = (|| {
        for arch in ["x86", "x64"] {
            let out = wine(tool, &pfx)
                .arg(project().join(format!("wine-gpu-check-{arch}.exe")))
                .arg("--json")
                .output()?;
            fs::write(root.join(format!("{arch}.stderr")), &out.stderr)?;
            fs::write(root.join(format!("{arch}.json")), &out.stdout)?;
            if !out.status.success() {
                return Err(io::Error::other(format!(
                    "{arch} diagnostics process failed"
                )));
            }
            let v: Value = serde_json::from_slice(&out.stdout).map_err(io::Error::other)?;
            if v["architecture"].as_str() != Some(arch) {
                return Err(io::Error::other(format!(
                    "Wrong diagnostic architecture: {arch}"
                )));
            }
            let tests = v["tests"]
                .as_array()
                .ok_or_else(|| io::Error::other("Invalid diagnostic report"))?;
            for (c, t) in [
                ("nvapi", "Initialize"),
                ("nvapi", "gpu0.temperature"),
                ("nvapi", "gpu0.clocks"),
                ("nvapi", "gpu0.utilization"),
                ("nvml", "init"),
                ("nvml", "gpu0.temperature"),
                ("nvml", "gpu0.power_mw"),
                ("nvml", "shutdown"),
                ("dx", "d3d11_device"),
            ] {
                if !tests
                    .iter()
                    .any(|r| r["component"] == c && r["test"] == t && r["status"] == "PASS")
                {
                    return Err(io::Error::other(format!(
                        "{arch} verification failed: {c}/{t}; reports {}",
                        root.display()
                    )));
                }
            }
            if !tests.iter().any(|r| {
                r["component"] == "dx"
                    && r["test"]
                        .as_str()
                        .is_some_and(|t| t.starts_with("d3d12_level_"))
                    && r["status"] == "PASS"
            }) {
                return Err(io::Error::other("No working D3D12 feature level"));
            }
            let mut dll_tests = tests
                .iter()
                .filter(|r| r["component"] == "nvml" && r["test"] == "dll")
                .peekable();
            if dll_tests.peek().is_none() || dll_tests.any(|r| r["status"] != "PASS") {
                return Err(io::Error::other(
                    "NVML name lookup failed; absolute fallback is insufficient",
                ));
            }
            if String::from_utf8_lossy(&out.stderr).contains("Fontconfig error") {
                return Err(io::Error::other("Fontconfig error in diagnostic output"));
            }
        }
        Ok(())
    })();
    let stop = Command::new(tool.join("files/bin/wineserver"))
        .env("WINEPREFIX", &pfx)
        .arg("-k")
        .status();
    let _ = Command::new(tool.join("files/bin/wineserver"))
        .env("WINEPREFIX", &pfx)
        .arg("-w")
        .status();
    result?;
    if !stop?.success() && !core::prefix_processes(&pfx)?.is_empty() {
        return Err(io::Error::other("Failed to stop verification prefix"));
    }
    log(&format!(
        "verify PASS {} reports {}",
        tool.display(),
        root.display()
    ))?;
    Ok(root)
}
fn backup(p: &Path) -> io::Result<PathBuf> {
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().parse::<u32>().ok() == Some(std::process::id()) {
            continue;
        }
        if let Ok(cmd) = fs::read(entry.path().join("cmdline"))
            && cmd.split(|b| *b == 0).any(|a| a.ends_with(b"/bin/lutris"))
        {
            return Err(io::Error::other(
                "Close Lutris before backing up its database and configuration",
            ));
        }
    }

    let _lock = core::lock(p)?;
    core::stopped(p)?;
    let usage = Command::new("du").args(["-sb"]).arg(p).output()?;
    if !usage.status.success() {
        return Err(io::Error::other("Cannot determine prefix backup size"));
    }
    let needed = String::from_utf8_lossy(&usage.stdout)
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| io::Error::other("Invalid du result"))?;
    let space = Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(core::state_dir()?)
        .output()?;
    let available = String::from_utf8_lossy(&space.stdout)
        .split_whitespace()
        .last()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| io::Error::other("Cannot determine free space"))?;
    if available < needed.saturating_add(1024 * 1024 * 1024) {
        return Err(io::Error::other(format!(
            "Full backup needs at least {} bytes including reserve; only {available} available",
            needed.saturating_add(1024 * 1024 * 1024)
        )));
    }
    log(&format!(
        "backup estimated prefix bytes {needed}; available {available}"
    ))?;
    let dest = core::state_dir()?.join(format!("backup-{}.tar", stamp()));
    core::run(
        Command::new("tar")
            .args(["--acls", "--xattrs", "--sparse", "-cpf"])
            .arg(&dest)
            .arg("-C")
            .arg(p)
            .arg("."),
    )?;
    let home = core::home();
    let candidates = [
        ".local/bin/wine-run",
        ".local/bin/wine",
        ".local/bin/wine-proton-manager",
        ".config/wine-run",
        ".local/share/applications/windows-proton.desktop",
        ".config/mimeapps.list",
        ".local/share/applications/mimeapps.list",
        ".local/share/lutris/games",
        ".local/share/lutris/pga.db",
        ".config/lutris",
    ];
    let mut list = Vec::new();
    let mut absent = vec![];
    for name in candidates {
        if fs::symlink_metadata(home.join(name)).is_ok() {
            list.extend_from_slice(name.as_bytes());
            list.push(0);
        } else {
            absent.push(name);
        }
    }
    let listing = dest.with_extension("host-files");
    fs::write(&listing, list)?;
    let host = dest.with_extension("host.tar");
    core::run(
        Command::new("tar")
            .args(["--acls", "--xattrs", "-cpf"])
            .arg(&host)
            .arg("-C")
            .arg(&home)
            .arg("--null")
            .arg("-T")
            .arg(&listing),
    )?;
    fs::write(host.with_extension("tar.sha256"), core::hash(&host)?)?;
    fs::write(
        dest.with_extension("absent.json"),
        serde_json::to_vec_pretty(&absent)?,
    )?;
    let sum = core::hash(&dest)?;
    fs::write(dest.with_extension("tar.sha256"), sum)?;
    log(&format!("backup {} -> {}", p.display(), dest.display()))?;
    Ok(dest)
}
fn restore(archive: &Path, target: &Path) -> io::Result<()> {
    if target.exists() {
        return Err(io::Error::other(
            "Restore target must not exist; restoration never overwrites a live prefix",
        ));
    }
    let sum = fs::read_to_string(archive.with_extension("tar.sha256"))?;
    if core::hash(archive)? != sum {
        return Err(io::Error::other("Backup digest mismatch"));
    }
    fs::create_dir_all(target)?;
    core::run(
        Command::new("tar")
            .args(["--acls", "--xattrs", "-xpf"])
            .arg(archive)
            .arg("-C")
            .arg(target),
    )?;
    log(&format!(
        "restore {} -> {}",
        archive.display(),
        target.display()
    ))
}
// Linux rename exchange provides an atomic transition even from the initial real directory.
unsafe extern "C" {
    fn renameat2(a: i32, b: *const i8, c: i32, d: *const i8, flags: u32) -> i32;
}
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(a.as_os_str().as_bytes())?;
    let b = std::ffi::CString::new(b.as_os_str().as_bytes())?;
    if unsafe { renameat2(-100, a.as_ptr(), -100, b.as_ptr(), 2) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn journal_file() -> io::Result<PathBuf> {
    Ok(core::state_dir()?.join(format!(
        "switch-{}.json",
        core::digest(custom().as_os_str().as_encoded_bytes())
    )))
}
fn recover_switch() -> io::Result<()> {
    let journal = journal_file()?;
    if !journal.exists() {
        return Ok(());
    }
    let v: Value = serde_json::from_slice(&fs::read(&journal)?).map_err(io::Error::other)?;
    let path = |key: &str| -> io::Result<PathBuf> {
        v[key]
            .as_str()
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("Invalid switch journal"))
    };
    let next = path("new")?;
    let pointer = path("pointer")?;
    let old = path("old")?;
    if custom().canonicalize().ok().as_ref() == Some(&next) {
        let previous = if pointer.is_dir() && !pointer.is_symlink() {
            let p = next
                .parent()
                .unwrap()
                .join(format!("recovered-previous-{}", stamp()));
            fs::rename(&pointer, &p)?;
            p
        } else {
            if pointer.is_symlink() {
                fs::remove_file(&pointer)?;
            }
            old
        };
        core::atomic(&previous_file()?, previous.as_os_str().as_encoded_bytes())?;
        log("Recovered completed atomic version switch")?;
    } else if pointer.is_symlink() {
        fs::remove_file(pointer)?;
        log("Discarded uncommitted version pointer")?;
    }
    fs::remove_file(journal)?;
    Ok(())
}
fn update() -> io::Result<()> {
    let p = prefix();
    let _lock = core::lock(&p)?;
    core::stopped(&p)?;
    let current = custom();
    if current.exists() {
        unused(&current)?;
    }
    let releases = current
        .parent()
        .unwrap()
        .join("proton-cachyos-custom-releases");
    fs::create_dir_all(&releases)?;
    let stage = releases.join(format!("candidate-{}", stamp()));
    fs::create_dir(&stage)?;
    log(&format!("update candidate {}", stage.display()))?;
    core::run(
        Command::new("cp")
            .args(["-a", "--reflink=auto"])
            .arg(source().join("."))
            .arg(&stage),
    )?;
    for file in [
        "proton-cachyos-nvml-x64.patch",
        "proton-cachyos-nvml-x86-experimental.patch",
        "proton-cachyos-nvml-mode.patch",
    ] {
        let path = project().join("compat").join(file);
        patch(&stage, &path, true)?;
        patch(&stage, &path, false)?;
        fs::copy(path, stage.join(file))?;
    }
    for arch in ["i386-unix", "i386-windows"] {
        let d = stage
            .join("files/lib/wine/nvidia-libs/nvml/wine")
            .join(arch);
        fs::create_dir_all(&d)?;
        let name = if arch == "i386-unix" {
            "nvml.so"
        } else {
            "nvml.dll"
        };
        fs::copy(
            project()
                .join("compat/wine-nvml-x86/wine")
                .join(arch)
                .join(name),
            d.join(name),
        )?;
    }
    let wine64 = stage.join("files/lib/wine/nvidia-libs/nvml/wine64");
    fs::create_dir_all(&wine64)?;
    for arch in ["x86_64-unix", "x86_64-windows"] {
        std::os::unix::fs::symlink(format!("../wine/{arch}"), wine64.join(arch))?;
    }
    let vdf = stage.join("compatibilitytool.vdf");
    let v = fs::read_to_string(&vdf)?
        .replace("\"proton-cachyos-slr\"", "\"proton-cachyos-slr-custom\"");
    fs::write(vdf, v)?;
    fs::write(
        stage.join("UPSTREAM_VERSION"),
        fs::read(source().join("version"))?,
    )?;
    let m = manifest(&stage)?;
    core::atomic(
        &stage.join("CUSTOM_MANIFEST.json"),
        &serde_json::to_vec_pretty(&m)?,
    )?;
    integrity(&stage)?;
    verify(&stage)?;
    core::stopped(&p)?;
    if current.exists() {
        unused(&current)?;
    }
    let pointer = current.with_extension(format!("next-{}", stamp()));
    std::os::unix::fs::symlink(&stage, &pointer)?;
    if current.exists() {
        let old = current.canonicalize()?;
        core::atomic(
            &journal_file()?,
            &serde_json::to_vec(&json!({"old":old,"new":stage,"pointer":pointer}))?,
        )?;
        exchange(&pointer, &current)?;
        let previous = if pointer.is_symlink() {
            fs::remove_file(&pointer)?;
            old
        } else {
            let prev = releases.join(format!("previous-{}", stamp()));
            fs::rename(&pointer, &prev)?;
            prev
        };
        core::atomic(&previous_file()?, previous.as_os_str().as_encoded_bytes())?;
    } else {
        fs::rename(&pointer, &current)?;
    }
    if journal_file()?.exists() {
        fs::remove_file(journal_file()?)?;
    }
    log(&format!("update activated {}", stage.display()))?;
    println!("Activated {}", stage.display());
    Ok(())
}
fn rollback() -> io::Result<()> {
    let p = prefix();
    let _lock = core::lock(&p)?;
    core::stopped(&p)?;
    unused(&custom())?;
    let prev = PathBuf::from(fs::read_to_string(previous_file()?)?);
    unused(&prev)?;
    integrity(&prev)?;
    let old = custom().canonicalize()?;
    let tmp = custom().with_extension("rollback-next");
    std::os::unix::fs::symlink(&prev, &tmp)?;
    fs::rename(&tmp, custom())?;
    core::atomic(&previous_file()?, old.as_os_str().as_encoded_bytes())?;
    log(&format!("rollback to {}", prev.display()))?;
    Ok(())
}
fn main() -> ExitCode {
    let result = (|| -> io::Result<()> {
        let args: Vec<String> = env::args().collect();
        let cmd = args.get(1).map(String::as_str).unwrap_or("--help");
        if cmd == "--help" {
            println!(
                "wine-proton-manager 0.1.1\nstatus | check | integrity | update | verify | backup | rollback | restore ARCHIVE NEW_DIRECTORY\nWINE_MANAGER_PREFIX, WINE_MANAGER_CUSTOM, WINE_MANAGER_SOURCE, WINE_GPU_PROJECT override test paths.\nbackup requires a stopped prefix and archives the complete prefix. restore only accepts a new directory."
            );
            return Ok(());
        }
        if cmd == "--version" {
            println!("wine-proton-manager 0.1.1");
            return Ok(());
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(core::state_dir()?.join("manager.lock"))?;
        lock.try_lock().map_err(io::Error::other)?;
        if cmd != "integrity" {
            recover_switch()?;
        }
        log(&format!("begin {cmd}"))?;
        match cmd {
            "status" => println!(
                "System: {}\nCustom: {}\nPrefix: {}\nActive processes: {:?}",
                fs::read_to_string(source().join("version"))?.trim(),
                custom().display(),
                prefix().display(),
                core::prefix_processes(&prefix())?
            ),
            "check" => {
                let temp = core::state_dir()?.join(format!("patch-check-{}", stamp()));
                fs::create_dir(&temp)?;
                fs::copy(source().join("proton"), temp.join("proton"))?;
                for name in [
                    "proton-cachyos-nvml-x64.patch",
                    "proton-cachyos-nvml-x86-experimental.patch",
                    "proton-cachyos-nvml-mode.patch",
                ] {
                    let patchfile = project().join("compat").join(name);
                    patch(&temp, &patchfile, true)?;
                    patch(&temp, &patchfile, false)?;
                }
                println!("Patches apply to {}", source().display());
            }
            "integrity" => {
                integrity(&custom())?;
                println!("Integrity verified: {}", custom().display());
            }
            "verify" => {
                integrity(&custom())?;
                println!("Reports {}", verify(&custom())?.display());
            }
            "update" => update()?,
            "rollback" => rollback()?,
            "backup" => println!("Backup {}", backup(&prefix())?.display()),
            "restore" => {
                if args.len() != 4 {
                    return Err(io::Error::other("restore ARCHIVE NEW_DIRECTORY"));
                }
                restore(Path::new(&args[2]), Path::new(&args[3]))?;
            }
            _ => return Err(io::Error::other("Unknown command; use --help")),
        }
        log(&format!("complete {cmd}"))?;
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = log(&format!("ERROR {e}"));
            eprintln!("wine-proton-manager: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = env::temp_dir().join(format!(
                "wine-manager-test-{}-{}",
                std::process::id(),
                stamp()
            ));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::write(fixture.0.join("data"), b"original").unwrap();
            std::os::unix::fs::symlink("data", fixture.0.join("link")).unwrap();
            let mut entries = serde_json::Map::new();
            inventory(&fixture.0, &fixture.0, &mut entries).unwrap();
            fs::write(
                fixture.0.join("CUSTOM_MANIFEST.json"),
                serde_json::to_vec(&json!({"files":entries})).unwrap(),
            )
            .unwrap();
            fixture
        }
        fn check_error(&self, expected: &str) {
            let err = integrity(&self.0).unwrap_err();
            assert!(err.to_string().contains(expected), "{err}");
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn intact() {
        let f = Fixture::new();
        integrity(&f.0).unwrap();
    }
    #[test]
    fn changed() {
        let f = Fixture::new();
        fs::write(f.0.join("data"), b"changed").unwrap();
        f.check_error("Integrity mismatch: data");
    }
    #[test]
    fn missing() {
        let f = Fixture::new();
        fs::remove_file(f.0.join("data")).unwrap();
        f.check_error("Missing file: data");
    }
    #[test]
    fn extra() {
        let f = Fixture::new();
        fs::write(f.0.join("extra"), b"extra").unwrap();
        f.check_error("Unexpected file: extra");
    }
    #[test]
    fn changed_symlink() {
        let f = Fixture::new();
        fs::remove_file(f.0.join("link")).unwrap();
        std::os::unix::fs::symlink("elsewhere", f.0.join("link")).unwrap();
        f.check_error("Integrity mismatch: link");
    }
    #[test]
    fn file_replaced_by_symlink() {
        let f = Fixture::new();
        fs::rename(f.0.join("data"), f.0.join("other")).unwrap();
        std::os::unix::fs::symlink("other", f.0.join("data")).unwrap();
        f.check_error("Integrity mismatch: data");
    }
    #[test]
    fn absent_manifest() {
        let f = Fixture::new();
        fs::remove_file(f.0.join("CUSTOM_MANIFEST.json")).unwrap();
        f.check_error("Required integrity manifest");
    }
    #[test]
    fn broken_manifest() {
        let f = Fixture::new();
        fs::write(f.0.join("CUSTOM_MANIFEST.json"), b"not json").unwrap();
        f.check_error("Invalid integrity manifest");
    }
    #[test]
    fn empty_manifest() {
        let f = Fixture::new();
        fs::write(f.0.join("CUSTOM_MANIFEST.json"), br#"{"files":{}}"#).unwrap();
        f.check_error("Integrity manifest is empty");
    }
    #[test]
    fn symlink_manifest() {
        let f = Fixture::new();
        fs::rename(f.0.join("CUSTOM_MANIFEST.json"), f.0.join("other.json")).unwrap();
        std::os::unix::fs::symlink("other.json", f.0.join("CUSTOM_MANIFEST.json")).unwrap();
        f.check_error("regular file");
    }
}

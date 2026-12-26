use std::{fs, io, path::Path, process::Command};
fn run(runtime: &Path, prefix: &Path, args: &[&str]) -> io::Result<()> {
    let status = Command::new(runtime.join("bin/wine"))
        .args(args)
        .env("WINEPREFIX", prefix)
        .env("PROTON_DISABLE_LSTEAMCLIENT", "1")
        .env(
            "LD_LIBRARY_PATH",
            format!(
                "{}:{}",
                runtime.join("lib/x86_64-linux-gnu").display(),
                runtime.join("lib/wine/x86_64-unix").display()
            ),
        )
        .env_remove("WINESERVERSOCKET")
        .env_remove("WINELOADERNOEXEC")
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("Wine failed: {status}")))
    }
}
pub fn prepare(runtime: &Path, prefix: &Path, x86: bool) -> io::Result<()> {
    let parent = prefix
        .parent()
        .ok_or_else(|| io::Error::other("Invalid prefix"))?;
    fs::create_dir_all(parent)?;
    // Atomic directory creation reserves this destination across launchers.
    fs::create_dir(prefix)?;
    fs::write(prefix.join(".standalone-transaction"), "preparing\n")?;
    let result = (|| {
        run(runtime, prefix, &["wineboot", "-u"])?;
        let server = Command::new(runtime.join("bin/wineserver"))
            .arg("-k")
            .env("WINEPREFIX", prefix)
            .env("PROTON_DISABLE_LSTEAMCLIENT", "1")
            .status()?;
        if !server.success() {
            return Err(io::Error::other("Unable to stop isolated WineServer"));
        }
        let status = Command::new(runtime.join("bin/wineserver"))
            .arg("-w")
            .env("WINEPREFIX", prefix)
            .env("PROTON_DISABLE_LSTEAMCLIENT", "1")
            .status()?;
        if !status.success() {
            return Err(io::Error::other("WineServer wait failed"));
        }
        let root = runtime.join("lib/wine");
        for (arch, dir) in [("x86_64-windows", "system32"), ("i386-windows", "syswow64")] {
            let dest = prefix.join("drive_c/windows").join(dir);
            for (folder, names) in [
                (
                    "dxvk",
                    vec!["d3d9.dll", "d3d10core.dll", "d3d11.dll", "dxgi.dll"],
                ),
                ("vkd3d-proton", vec!["d3d12.dll", "d3d12core.dll"]),
                (
                    "nvapi",
                    vec![if dir == "system32" {
                        "nvapi64.dll"
                    } else {
                        "nvapi.dll"
                    }],
                ),
            ] {
                for name in names {
                    let src = root.join(folder).join(arch).join(name);
                    let target = dest.join(name);
                    if target.exists() {
                        fs::remove_file(&target)?;
                    }
                    fs::copy(src, target)?;
                }
            }
            if dir == "system32" || x86 {
                fs::copy(
                    root.join("nvidia-libs/nvml/wine")
                        .join(arch)
                        .join("nvml.dll"),
                    dest.join("nvml.dll"),
                )?;
            }
        }
        fs::write(
            prefix.join(".standalone-runtime"),
            format!("{}\nx86-nvml={}\n", runtime.canonicalize()?.display(), x86),
        )?;
        fs::remove_file(prefix.join(".standalone-transaction"))?;
        Ok(())
    })();
    if result.is_err() {
        eprintln!(
            "Preparation failed; isolated partial prefix retained at {} for inspection. Production prefixes unaffected.",
            prefix.display()
        );
    }
    result
}
pub fn rollback(prefix: &Path) -> io::Result<()> {
    if !prefix.join(".standalone-runtime").exists() {
        return Err(io::Error::other("Not a managed standalone prefix"));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let dest = prefix.with_extension(format!("rollback-{stamp}"));
    // Retain every file rather than deleting user data.
    fs::rename(prefix, &dest)?;
    println!(
        "Prefix retained at {}. Restore by renaming it to {} while Wine is stopped.",
        dest.display(),
        prefix.display()
    );
    Ok(())
}

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};
pub fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").expect("HOME required"))
}
pub fn state_dir() -> io::Result<PathBuf> {
    let p = home().join(".local/state/wine-proton-manager");
    fs::create_dir_all(&p)?;
    Ok(p)
}
pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    p.canonicalize()
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn hash(p: &Path) -> io::Result<String> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 1048576];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
pub fn key(prefix: &Path) -> io::Result<String> {
    Ok(digest(canonical(prefix)?.as_os_str().as_encoded_bytes())[..24].into())
}
pub fn lock(prefix: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(state_dir()?.join(format!("{}.lock", key(prefix)?)))?;
    f.lock()?;
    Ok(f)
}
pub fn bus(prefix: &Path) -> io::Result<String> {
    if canonical(prefix)? == Path::new("/wine") {
        Ok("com.steampowered.Appf0e9067669575513aede5a0d41e6eb92".into())
    } else {
        Ok(format!("com.steampowered.App{}", key(prefix)?))
    }
}
pub fn active_bus(name: &str) -> io::Result<bool> {
    let o = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            "s",
            name,
        ])
        .output()?;
    if !o.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ));
    }
    match String::from_utf8_lossy(&o.stdout).trim() {
        "b true" => Ok(true),
        "b false" => Ok(false),
        s => Err(io::Error::other(format!("Unexpected D-Bus result: {s}"))),
    }
}
pub fn prefix_processes(prefix: &Path) -> io::Result<Vec<(u32, PathBuf)>> {
    let target = canonical(prefix)?;
    let mut found = vec![];
    for e in fs::read_dir("/proc")? {
        let e = e?;
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(bytes) = fs::read(e.path().join("environ")) else {
            continue;
        };
        let matches = bytes
            .split(|b| *b == 0)
            .filter_map(|v| v.strip_prefix(b"WINEPREFIX="))
            .any(|v| {
                use std::os::unix::ffi::OsStrExt;
                canonical(Path::new(std::ffi::OsStr::from_bytes(v))).is_ok_and(|p| p == target)
            });
        if !matches {
            continue;
        }
        let Ok(exe) = fs::read_link(e.path().join("exe")) else {
            continue;
        };
        let t = exe.to_string_lossy();
        if t.contains("/wine/") || t.ends_with("/wine") || t.ends_with("/wineserver") {
            let host = exe
                .strip_prefix("/run/host")
                .map(|p| Path::new("/").join(p))
                .unwrap_or(exe);
            found.push((pid, host));
        }
    }
    Ok(found)
}
pub fn stopped(prefix: &Path) -> io::Result<()> {
    let processes = prefix_processes(prefix)?;
    if !processes.is_empty() || active_bus(&bus(prefix)?)? {
        return Err(io::Error::other(format!(
            "Prefix {} is active; close applications and stop its container first",
            prefix.display()
        )));
    }
    Ok(())
}
pub fn check_runtime(prefix: &Path, proton: &Path) -> io::Result<()> {
    let expected = canonical(&proton.join("files"))?;
    for (pid, exe) in prefix_processes(prefix)? {
        if !exe.starts_with(&expected) {
            return Err(io::Error::other(format!(
                "Prefix in use by PID {pid}: {}; requested {}",
                exe.display(),
                proton.display()
            )));
        }
    }
    Ok(())
}
pub fn run(c: &mut Command) -> io::Result<()> {
    let s = c.status()?;
    if s.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("Command failed ({s}): {c:?}")))
    }
}
pub fn atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(tmp, path)?;
    File::open(path.parent().unwrap())?.sync_all()
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Owner {
    pub proton: PathBuf,
    pub nvml_x86: bool,
}
pub fn owner_path(prefix: &Path) -> io::Result<PathBuf> {
    Ok(state_dir()?.join(format!("{}.json", key(prefix)?)))
}
pub fn owner(prefix: &Path) -> io::Result<Option<Owner>> {
    let p = owner_path(prefix)?;
    if !p.exists() {
        return Ok(None);
    }
    Ok(Some(
        serde_json::from_slice(&fs::read(p)?).map_err(io::Error::other)?,
    ))
}
pub fn write_owner(prefix: &Path, o: &Owner) -> io::Result<()> {
    atomic(
        &owner_path(prefix)?,
        &serde_json::to_vec_pretty(o).map_err(io::Error::other)?,
    )
}
// Only delete DLLs whose digest matches the manifest written by this tool.
pub fn configure_x86(prefix: &Path, proton: &Path, enabled: bool) -> io::Result<()> {
    let pfx = if prefix.join("pfx").exists() {
        prefix.join("pfx")
    } else {
        prefix.to_path_buf()
    };
    let dll = pfx.join("drive_c/windows/syswow64/nvml.dll");
    let manifest = state_dir()?.join(format!("{}-nvml32.json", key(prefix)?));
    let src = proton.join("files/lib/wine/nvidia-libs/nvml/wine/i386-windows/nvml.dll");
    if enabled {
        if !src.is_file() {
            return Err(io::Error::other(
                "Selected Proton has no experimental x86 NVML",
            ));
        }
        let expected = hash(&src)?;
        if dll.exists() {
            let actual = hash(&dll)?;
            if actual != expected {
                return Err(io::Error::other(
                    "Refusing to replace an unowned x86 nvml.dll",
                ));
            }
        } else {
            fs::create_dir_all(dll.parent().unwrap())?;
            fs::copy(&src, &dll)?;
        }
        atomic(&manifest, expected.as_bytes())?;
    } else if manifest.exists() {
        let expected = fs::read_to_string(&manifest)?;
        if dll.exists() {
            if hash(&dll)? != expected {
                return Err(io::Error::other("Owned x86 NVML changed; refusing removal"));
            }
            fs::remove_file(&dll)?;
        }
        fs::remove_file(manifest)?;
    } else if dll.exists() && src.exists() && hash(&dll)? == hash(&src)? {
        return Err(io::Error::other(
            "x86 NVML exists without ownership record; back it up and remove explicitly before disabling",
        ));
    }
    Ok(())
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub proton: String,
    pub nvml_x86: bool,
}
pub fn settings() -> io::Result<Settings> {
    let path = home().join(".config/wine-run/config.json");
    if !path.exists() {
        return Ok(Settings {
            proton: "original".into(),
            nvml_x86: false,
        });
    }
    serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)
}
#[cfg(test)]mod tests {
use super::*;
fn fixture(name:&str)->PathBuf{let p=home().join(format!("Projects/wine-runtime-core/work/{name}-{}",std::process::id()));fs::create_dir_all(&p).unwrap();p}
#[test]fn lock_is_held_by_duplicate_and_released_on_last_close(){let p=fixture("lock");let first=lock(&p).unwrap();let guard=first.try_clone().unwrap();let second=OpenOptions::new().read(true).write(true).open(state_dir().unwrap().join(format!("{}.lock",key(&p).unwrap()))).unwrap();assert!(second.try_lock().is_err());drop(first);assert!(second.try_lock().is_err());drop(guard);assert!(second.try_lock().is_ok());}
#[test]fn only_owned_unchanged_nvml_can_be_removed(){let p=fixture("owned");let tool=fixture("tool");let src=tool.join("files/lib/wine/nvidia-libs/nvml/wine/i386-windows/nvml.dll");fs::create_dir_all(src.parent().unwrap()).unwrap();fs::write(&src,b"owned-dll").unwrap();configure_x86(&p,&tool,true).unwrap();let dst=p.join("drive_c/windows/syswow64/nvml.dll");fs::write(&dst,b"third-party-dll").unwrap();assert!(configure_x86(&p,&tool,false).is_err());assert_eq!(fs::read(&dst).unwrap(),b"third-party-dll");fs::write(&dst,b"owned-dll").unwrap();configure_x86(&p,&tool,false).unwrap();assert!(!dst.exists());fs::write(&dst,b"unrelated").unwrap();configure_x86(&p,&tool,false).unwrap();assert_eq!(fs::read(&dst).unwrap(),b"unrelated");}
}

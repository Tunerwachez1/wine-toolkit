use std::{
    fs::{self, File, OpenOptions},
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};
unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}
pub fn canonical_destination(path: &Path) -> io::Result<PathBuf> {
    if path.exists() {
        return path.canonicalize();
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing parent"))?;
    fs::create_dir_all(parent)?;
    Ok(parent.canonicalize()?.join(
        path.file_name()
            .ok_or_else(|| io::Error::other("Missing prefix name"))?,
    ))
}
pub fn acquire(prefix: &Path, exclusive: bool) -> io::Result<File> {
    let name = prefix
        .file_name()
        .ok_or_else(|| io::Error::other("Missing prefix name"))?;
    let mut filename = std::ffi::OsString::from(".");
    filename.push(name);
    filename.push(".standalone.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(prefix.with_file_name(filename))?;
    if unsafe { flock(file.as_raw_fd(), if exclusive { 2 | 4 } else { 1 | 4 }) } != 0 {
        return Err(io::Error::other(
            "Prefix busy: conflicting launch or maintenance",
        ));
    }
    Ok(file)
}
pub fn external_users(prefix: &Path) -> io::Result<Vec<u32>> {
    let mut users = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        if let Ok(env) = fs::read(entry.path().join("environ")) {
            for item in env.split(|b| *b == 0) {
                if let Some(value) = item.strip_prefix(b"WINEPREFIX=") {
                    use std::os::unix::ffi::OsStrExt;
                    if Path::new(std::ffi::OsStr::from_bytes(value))
                        .canonicalize()
                        .ok()
                        .as_deref()
                        == Some(prefix)
                    {
                        users.push(pid);
                        break;
                    }
                }
            }
        }
    }
    Ok(users)
}

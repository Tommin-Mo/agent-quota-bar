// Swift and Rust coordinate on the same permanent, per-file .flock inode.
use chrono::Local;
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

pub(crate) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid local statistics")
}
fn mkdir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    if !dir.symlink_metadata()?.is_dir() {
        return Err(invalid());
    }
    Ok(())
}
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(invalid());
    }
    Ok(f)
}
pub(crate) fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    let file = match open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    const MAX: u64 = 64 * 1024 * 1024;
    if file.metadata()?.len() > MAX {
        return Err(invalid());
    }
    file.take(MAX + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX {
        return Err(invalid());
    }
    Ok(Some(data))
}
pub(crate) fn lock(path: &Path) -> io::Result<File> {
    mkdir(path.parent().ok_or_else(invalid)?)?;
    let p = path.with_added_extension("flock");
    let f = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    if !f.metadata()?.is_file() {
        return Err(invalid());
    }
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(std::fs::TryLockError::Error(e)) if e.kind() != io::ErrorKind::Interrupted => {
                return Err(e)
            }
            Err(_) if start.elapsed() >= Duration::from_secs(2) => {
                return Err(io::ErrorKind::TimedOut.into())
            }
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

pub(crate) fn atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(invalid)?;
    let temp = parent.join(format!(
        ".write-{}-{}",
        std::process::id(),
        Local::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let mut f = new_file(&temp)?;
    let result = (|| {
        f.write_all(bytes)?;
        // Rust's file sync on macOS uses F_FULLFSYNC with an fsync fallback.
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, path)?;
        let _ = File::open(parent).and_then(|d| d.sync_all());
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(crate) fn backup(path: &Path, bytes: &[u8], corrupt: bool) -> io::Result<()> {
    let parent = path.parent().ok_or_else(invalid)?;
    let now = Local::now();
    let stamp = now.format("%Y%m%d-%H%M%S");
    if corrupt {
        for i in 0..100 {
            let p = path.with_added_extension(format!("corrupt-{stamp}-{i}"));
            let mut f = match new_file(&p) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                f => f?,
            };
            f.write_all(bytes)?;
            return f.sync_all();
        }
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let directory = parent.join("backups");
    mkdir(&directory)?;
    let mut copies = Vec::new();
    for file in fs::read_dir(&directory)? {
        let file = file?;
        let name = file.file_name();
        let Some(time) = name
            .to_str()
            .and_then(|n| n.strip_prefix("history-"))
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        if time.len() != 15
            || !time.bytes().enumerate().all(|(i, b)| {
                if i == 8 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
            || !file.file_type()?.is_file()
        {
            continue;
        }
        copies.push((file.metadata()?.modified()?, file.path()));
    }
    copies.sort_unstable_by_key(|b| std::cmp::Reverse(b.0));
    if copies.first().is_some_and(|(t, _)| {
        SystemTime::now().duration_since(*t).unwrap_or_default() < Duration::from_secs(3600)
    }) {
        return Ok(());
    }
    let p = directory.join(format!("history-{stamp}.json"));
    let mut f = new_file(&p)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    for (_, p) in copies.into_iter().skip(19) {
        let _ = fs::remove_file(p);
    }
    Ok(())
}

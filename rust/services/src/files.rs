use super::*;
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

fn dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn create_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}
fn suffix(path: &Path, extra: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(extra);
    PathBuf::from(name)
}
// Same permanent inode as Swift O_EXLOCK and the Node writer. Never unlink after unlocking.
pub(crate) fn lock(path: &Path, extension: &str, wait: bool) -> Result<File, String> {
    lock_for(
        path,
        extension,
        if wait {
            Duration::from_secs(2)
        } else {
            Duration::ZERO
        },
    )
}
pub(crate) fn lock_for(path: &Path, extension: &str, timeout: Duration) -> Result<File, String> {
    create_dir(dir(path)).map_err(|_| "无法创建配置目录")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(suffix(path, extension))
        .map_err(|_| "无法打开配置锁")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("配置锁无效".into());
    }
    let until = Instant::now() + timeout;
    let delay = Duration::from_millis(if timeout > Duration::from_secs(2) {
        100
    } else {
        5
    });
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => sleep(delay),
            Err(std::fs::TryLockError::WouldBlock) => return Err("文件正忙，请稍后重试".into()),
            Err(_) => return Err("无法锁定配置文件".into()),
        }
    }
}
pub(crate) fn bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取文件".into()),
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("文件类型无效".into());
    }
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut raw = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "读取文件失败")?;
    if raw.len() as u64 > LIMIT {
        return Err("配置或快照过大，未修改原文件".into());
    }
    Ok(Some(raw))
}
fn sync(file: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    // SAFETY: the fd belongs to the live File. F_FULLFSYNC takes no pointer.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC, 0) } == 0 {
        return Ok(());
    }
    file.sync_all()
}
fn atomic(path: &Path, data: &[u8], replace: bool, durable: bool) -> io::Result<()> {
    let d = dir(path);
    create_dir(d)?;
    let mut file = tempfile::Builder::new().prefix(".write-").tempfile_in(d)?;
    file.write_all(data)?;
    if durable {
        sync(file.as_file())?
    }
    if replace {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    if durable {
        let _ = File::open(d).and_then(|f| f.sync_all());
    }
    Ok(())
}
pub(crate) fn write(path: &Path, data: &[u8], durable: bool) -> Result<(), String> {
    if data.len() > 16 * 1024 * 1024 {
        return Err("新文件过大，未覆盖原数据".into());
    }
    atomic(path, data, true, durable).map_err(|_| "无法原子写入文件".into())
}
pub(crate) fn corrupt_backup(path: &Path, data: &[u8]) -> Result<PathBuf, String> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    for i in 1..=1000 {
        let n = if i == 1 {
            String::new()
        } else {
            format!("-{i}")
        };
        let target = suffix(path, &format!(".corrupt-{stamp}{n}"));
        match atomic(&target, data, false, true) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    Err("配置文件格式损坏且无法备份，已停止写入".into())
}
pub(crate) fn backup(path: &Path, data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    let d = dir(path).join("backups");
    create_dir(&d).map_err(|_| "无法建立配置备份目录")?;
    let prefix = format!(
        "{}-",
        path.file_stem()
            .and_then(|s| s.to_str())
            .ok_or("配置文件名无效")?
    );
    let mut files = Vec::new();
    for entry in fs::read_dir(&d).map_err(|_| "无法列出备份目录")?.flatten() {
        let name = entry.file_name();
        let Some(s) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        if s.len() != 15
            || !s.bytes().enumerate().all(|(i, b)| {
                if i == 8 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            continue;
        }
        if !entry.file_type().is_ok_and(|m| m.is_file()) {
            continue;
        }
        if let Ok(m) = entry.metadata().and_then(|m| m.modified()) {
            files.push((m, entry.path()))
        }
    }
    files.sort_unstable();
    if files.last().is_some_and(|(t, _)| {
        SystemTime::now().duration_since(*t).unwrap_or_default() < Duration::from_secs(3600)
    }) {
        return Ok(());
    }
    let target = d.join(format!(
        "{prefix}{}.json",
        Local::now().format("%Y%m%d-%H%M%S")
    ));
    atomic(&target, data, false, true).map_err(|_| "备份失败，已保留原配置")?;
    for (_, old) in files.iter().take(files.len().saturating_sub(19)) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

//! Builds `clouds-wasm` with a patched `rust-src` (hooking `__clouds_now_ms` and
//! `__clouds_fs_*` into `std::sys::{time,fs}::unsupported`) and runs `wasm-bindgen`
//! to update `clouds.js` and `clouds_bg.wasm` at the repository root.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PATCH_MARKER: &str = ".clouds-patched-v1";

const TIME_UNSUPPORTED_RS: &str = r#"use crate::time::Duration;

unsafe extern "C" {
    fn __clouds_now_ms() -> f64;
}

fn now_duration() -> Duration {
    let ms = unsafe { __clouds_now_ms() };
    if ms.is_finite() && ms >= 0.0 {
        Duration::from_secs_f64(ms / 1000.0)
    } else {
        Duration::ZERO
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Instant(Duration);

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct SystemTime(Duration);

pub const UNIX_EPOCH: SystemTime = SystemTime(Duration::from_secs(0));

impl Instant {
    pub fn now() -> Instant {
        Instant(now_duration())
    }

    pub fn checked_sub_instant(&self, other: &Instant) -> Option<Duration> {
        self.0.checked_sub(other.0)
    }

    pub fn checked_add_duration(&self, other: &Duration) -> Option<Instant> {
        Some(Instant(self.0.checked_add(*other)?))
    }

    pub fn checked_sub_duration(&self, other: &Duration) -> Option<Instant> {
        Some(Instant(self.0.checked_sub(*other)?))
    }
}

impl SystemTime {
    pub const MAX: SystemTime = SystemTime(Duration::MAX);

    pub const MIN: SystemTime = SystemTime(Duration::ZERO);

    pub fn now() -> SystemTime {
        SystemTime(now_duration())
    }

    pub fn sub_time(&self, other: &SystemTime) -> Result<Duration, Duration> {
        self.0.checked_sub(other.0).ok_or_else(|| other.0 - self.0)
    }

    pub fn checked_add_duration(&self, other: &Duration) -> Option<SystemTime> {
        Some(SystemTime(self.0.checked_add(*other)?))
    }

    pub fn checked_sub_duration(&self, other: &Duration) -> Option<SystemTime> {
        Some(SystemTime(self.0.checked_sub(*other)?))
    }
}
"#;

const FS_UNSUPPORTED_RS: &str = r#"use crate::ffi::OsString;
use crate::fmt;
use crate::fs::TryLockError;
use crate::io::{self, BorrowedCursor, IoSlice, IoSliceMut, SeekFrom};
use crate::path::{Path, PathBuf};
use crate::sync::Mutex;
pub use crate::sys::fs::common::Dir;
use crate::sys::time::{SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn __clouds_fs_read(path_ptr: *const u8, path_len: usize, out_len: *mut usize) -> *mut u8;
    fn __clouds_fs_write(path_ptr: *const u8, path_len: usize, data_ptr: *const u8, data_len: usize);
    fn __clouds_fs_readdir(path_ptr: *const u8, path_len: usize, out_len: *mut usize) -> *mut u8;
    fn __clouds_fs_stat(
        path_ptr: *const u8,
        path_len: usize,
        out_size: *mut u64,
        out_is_dir: *mut bool,
    ) -> bool;
    fn __clouds_fs_free(ptr: *mut u8, len: usize);
    fn __clouds_fs_remove_file(path_ptr: *const u8, path_len: usize) -> bool;
    fn __clouds_fs_remove_dir_all(path_ptr: *const u8, path_len: usize) -> usize;
    fn __clouds_fs_rename(
        from_ptr: *const u8,
        from_len: usize,
        to_ptr: *const u8,
        to_len: usize,
    ) -> bool;
}

fn path_str(p: &Path) -> io::Result<&str> {
    p.to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 path"))
}

fn vfs_read_bytes(path: &str) -> Option<Vec<u8>> {
    let mut len = 0usize;
    let ptr = unsafe { __clouds_fs_read(path.as_ptr(), path.len(), &mut len) };
    if ptr.is_null() {
        return None;
    }
    let slice = unsafe { crate::slice::from_raw_parts(ptr, len) };
    let out = slice.to_vec();
    unsafe { __clouds_fs_free(ptr, len) };
    Some(out)
}

fn vfs_stat_raw(path: &str) -> Option<(u64, bool)> {
    let mut size = 0u64;
    let mut is_dir = false;
    if unsafe { __clouds_fs_stat(path.as_ptr(), path.len(), &mut size, &mut is_dir) } {
        Some((size, is_dir))
    } else {
        None
    }
}

pub struct File {
    path: String,
    data: Mutex<Vec<u8>>,
    pos: Mutex<usize>,
    write_on_drop: bool,
    append: bool,
}

impl Drop for File {
    fn drop(&mut self) {
        if self.write_on_drop {
            let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                __clouds_fs_write(
                    self.path.as_ptr(),
                    self.path.len(),
                    data.as_ptr(),
                    data.len(),
                );
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileAttr {
    size: u64,
    is_dir: bool,
}

pub struct ReadDir {
    dir: PathBuf,
    entries: crate::vec::IntoIter<String>,
}

#[derive(Clone, Debug)]
pub struct DirEntry {
    path: PathBuf,
    name: OsString,
}

#[derive(Clone, Debug)]
pub struct OpenOptions {
    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
}

#[derive(Copy, Clone, Debug, Default)]
pub struct FileTimes {}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FilePermissions(bool);

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct FileType {
    is_dir: bool,
}

#[derive(Debug)]
pub struct DirBuilder {}

impl FileAttr {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn perm(&self) -> FilePermissions {
        FilePermissions(false)
    }

    pub fn file_type(&self) -> FileType {
        FileType { is_dir: self.is_dir }
    }

    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(UNIX_EPOCH)
    }

    pub fn accessed(&self) -> io::Result<SystemTime> {
        Ok(UNIX_EPOCH)
    }

    pub fn created(&self) -> io::Result<SystemTime> {
        Ok(UNIX_EPOCH)
    }
}

impl FilePermissions {
    pub fn readonly(&self) -> bool {
        self.0
    }

    pub fn set_readonly(&mut self, readonly: bool) {
        self.0 = readonly;
    }
}

impl FileTimes {
    pub fn set_accessed(&mut self, _t: SystemTime) {}
    pub fn set_modified(&mut self, _t: SystemTime) {}
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.is_dir
    }

    pub fn is_file(&self) -> bool {
        !self.is_dir
    }

    pub fn is_symlink(&self) -> bool {
        false
    }
}

impl fmt::Debug for ReadDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadDir").field("dir", &self.dir).finish()
    }
}

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;

    fn next(&mut self) -> Option<io::Result<DirEntry>> {
        let name = self.entries.next()?;
        let path = self.dir.join(&name);
        Some(Ok(DirEntry {
            path,
            name: OsString::from(name),
        }))
    }
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn file_name(&self) -> OsString {
        self.name.clone()
    }

    pub fn metadata(&self) -> io::Result<FileAttr> {
        stat(&self.path)
    }

    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(stat(&self.path)?.file_type())
    }
}

impl OpenOptions {
    pub fn new() -> OpenOptions {
        OpenOptions {
            read: false,
            write: false,
            append: false,
            truncate: false,
            create: false,
            create_new: false,
        }
    }

    pub fn read(&mut self, read: bool) {
        self.read = read;
    }
    pub fn write(&mut self, write: bool) {
        self.write = write;
    }
    pub fn append(&mut self, append: bool) {
        self.append = append;
    }
    pub fn truncate(&mut self, truncate: bool) {
        self.truncate = truncate;
    }
    pub fn create(&mut self, create: bool) {
        self.create = create;
    }
    pub fn create_new(&mut self, create_new: bool) {
        self.create_new = create_new;
    }
}

impl File {
    pub fn open(path: &Path, opts: &OpenOptions) -> io::Result<File> {
        let s = path_str(path)?;
        if opts.create_new && vfs_stat_raw(s).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "file already exists",
            ));
        }
        let write_mode = opts.write || opts.append;
        let existing = vfs_read_bytes(s);
        let data = match existing {
            Some(bytes) => {
                if opts.truncate && write_mode {
                    Vec::new()
                } else {
                    bytes
                }
            }
            None => {
                if write_mode && (opts.create || opts.create_new) {
                    Vec::new()
                } else {
                    return Err(io::Error::new(io::ErrorKind::NotFound, "file not found"));
                }
            }
        };
        let start_pos = if opts.append { data.len() } else { 0 };
        Ok(File {
            path: s.to_string(),
            data: Mutex::new(data),
            pos: Mutex::new(start_pos),
            write_on_drop: write_mode,
            append: opts.append,
        })
    }

    pub fn file_attr(&self) -> io::Result<FileAttr> {
        let len = self.data.lock().unwrap_or_else(|e| e.into_inner()).len() as u64;
        Ok(FileAttr {
            size: len,
            is_dir: false,
        })
    }

    pub fn fsync(&self) -> io::Result<()> {
        self.flush()
    }

    pub fn datasync(&self) -> io::Result<()> {
        self.flush()
    }

    pub fn lock(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn lock_shared(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn try_lock(&self) -> Result<(), TryLockError> {
        Ok(())
    }

    pub fn try_lock_shared(&self) -> Result<(), TryLockError> {
        Ok(())
    }

    pub fn unlock(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn truncate(&self, size: u64) -> io::Result<()> {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        data.resize(size as usize, 0);
        Ok(())
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut pos = self.pos.lock().unwrap_or_else(|e| e.into_inner());
        if *pos >= data.len() {
            return Ok(0);
        }
        let avail = &data[*pos..];
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        *pos += n;
        Ok(n)
    }

    pub fn read_vectored(&self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        let mut total = 0;
        for b in bufs {
            let n = self.read(b)?;
            total += n;
            if n < b.len() {
                break;
            }
        }
        Ok(total)
    }

    pub fn is_read_vectored(&self) -> bool {
        false
    }

    pub fn read_buf(&self, mut cursor: BorrowedCursor<'_, u8>) -> io::Result<()> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut pos = self.pos.lock().unwrap_or_else(|e| e.into_inner());
        if *pos >= data.len() {
            return Ok(());
        }
        let avail = &data[*pos..];
        let n = avail.len().min(cursor.capacity());
        cursor.append(&avail[..n]);
        *pos += n;
        Ok(())
    }

    pub fn write(&self, buf: &[u8]) -> io::Result<usize> {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut pos = self.pos.lock().unwrap_or_else(|e| e.into_inner());
        if self.append {
            *pos = data.len();
        }
        let end = *pos + buf.len();
        if end > data.len() {
            data.resize(end, 0);
        }
        data[*pos..end].copy_from_slice(buf);
        *pos = end;
        Ok(buf.len())
    }

    pub fn write_vectored(&self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        let mut total = 0;
        for b in bufs {
            total += self.write(b)?;
        }
        Ok(total)
    }

    pub fn is_write_vectored(&self) -> bool {
        false
    }

    pub fn flush(&self) -> io::Result<()> {
        if self.write_on_drop {
            let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                __clouds_fs_write(
                    self.path.as_ptr(),
                    self.path.len(),
                    data.as_ptr(),
                    data.len(),
                );
            }
        }
        Ok(())
    }

    pub fn seek(&self, pos: SeekFrom) -> io::Result<u64> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut cur = self.pos.lock().unwrap_or_else(|e| e.into_inner());
        let next: i64 = match pos {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(off) => data.len() as i64 + off,
            SeekFrom::Current(off) => *cur as i64 + off,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seek to negative position",
            ));
        }
        *cur = next as usize;
        Ok(*cur as u64)
    }

    pub fn size(&self) -> Option<io::Result<u64>> {
        let len = self.data.lock().unwrap_or_else(|e| e.into_inner()).len() as u64;
        Some(Ok(len))
    }

    pub fn tell(&self) -> io::Result<u64> {
        Ok(*self.pos.lock().unwrap_or_else(|e| e.into_inner()) as u64)
    }

    pub fn duplicate(&self) -> io::Result<File> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let pos = *self.pos.lock().unwrap_or_else(|e| e.into_inner());
        Ok(File {
            path: self.path.clone(),
            data: Mutex::new(data),
            pos: Mutex::new(pos),
            write_on_drop: self.write_on_drop,
            append: self.append,
        })
    }

    pub fn set_permissions(&self, _perm: FilePermissions) -> io::Result<()> {
        Ok(())
    }

    pub fn set_times(&self, _times: FileTimes) -> io::Result<()> {
        Ok(())
    }
}

impl DirBuilder {
    pub fn new() -> DirBuilder {
        DirBuilder {}
    }

    pub fn mkdir(&self, _p: &Path) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File").field("path", &self.path).finish()
    }
}

pub fn readdir(p: &Path) -> io::Result<ReadDir> {
    let s = path_str(p)?;
    let mut len = 0usize;
    let ptr = unsafe { __clouds_fs_readdir(s.as_ptr(), s.len(), &mut len) };
    let mut entries = Vec::new();
    if !ptr.is_null() && len > 0 {
        let slice = unsafe { crate::slice::from_raw_parts(ptr, len) };
        for part in slice.split(|&b| b == 0) {
            if !part.is_empty()
                && let Ok(name) = crate::str::from_utf8(part)
            {
                entries.push(name.to_string());
            }
        }
        unsafe { __clouds_fs_free(ptr, len) };
    } else if vfs_stat_raw(s).is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "directory not found"));
    }
    Ok(ReadDir {
        dir: p.to_path_buf(),
        entries: entries.into_iter(),
    })
}

pub fn unlink(p: &Path) -> io::Result<()> {
    let s = path_str(p)?;
    if unsafe { __clouds_fs_remove_file(s.as_ptr(), s.len()) } {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::NotFound, "file not found"))
    }
}

pub fn rename(old: &Path, new: &Path) -> io::Result<()> {
    let old_s = path_str(old)?;
    let new_s = path_str(new)?;
    if unsafe { __clouds_fs_rename(old_s.as_ptr(), old_s.len(), new_s.as_ptr(), new_s.len()) } {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::NotFound, "path not found"))
    }
}

pub fn set_perm(_p: &Path, _perm: FilePermissions) -> io::Result<()> {
    Ok(())
}

pub fn set_perm_nofollow(_p: &Path, _perm: FilePermissions) -> io::Result<()> {
    Ok(())
}

pub fn set_times(_p: &Path, _times: FileTimes) -> io::Result<()> {
    Ok(())
}

pub fn set_times_nofollow(_p: &Path, _times: FileTimes) -> io::Result<()> {
    Ok(())
}

pub fn rmdir(p: &Path) -> io::Result<()> {
    remove_dir_all(p)
}

pub fn remove_dir_all(path: &Path) -> io::Result<()> {
    let s = path_str(path)?;
    unsafe { __clouds_fs_remove_dir_all(s.as_ptr(), s.len()) };
    Ok(())
}

pub fn exists(path: &Path) -> io::Result<bool> {
    let s = path_str(path)?;
    Ok(vfs_stat_raw(s).is_some())
}

pub fn readlink(_p: &Path) -> io::Result<PathBuf> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "symlinks unsupported"))
}

pub fn symlink(_original: &Path, _link: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "symlinks unsupported"))
}

pub fn link(_src: &Path, _dst: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "links unsupported"))
}

pub fn stat(p: &Path) -> io::Result<FileAttr> {
    let s = path_str(p)?;
    match vfs_stat_raw(s) {
        Some((size, is_dir)) => Ok(FileAttr { size, is_dir }),
        None => Err(io::Error::new(io::ErrorKind::NotFound, "path not found")),
    }
}

pub fn lstat(p: &Path) -> io::Result<FileAttr> {
    stat(p)
}

pub fn canonicalize(p: &Path) -> io::Result<PathBuf> {
    Ok(p.to_path_buf())
}

pub fn copy(from: &Path, to: &Path) -> io::Result<u64> {
    let from_s = path_str(from)?;
    let to_s = path_str(to)?;
    let bytes = vfs_read_bytes(from_s)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "source not found"))?;
    unsafe {
        __clouds_fs_write(
            to_s.as_ptr(),
            to_s.len(),
            bytes.as_ptr(),
            bytes.len(),
        );
    }
    Ok(bytes.len() as u64)
}
"#;

const PATHS_UNSUPPORTED_RS: &str = r#"use crate::ffi::{OsStr, OsString};
use crate::io;
use crate::marker::PhantomData;
use crate::path::{self, PathBuf};
use crate::fmt;

pub fn getcwd() -> io::Result<PathBuf> {
    Ok(PathBuf::from("."))
}

pub fn chdir(_: &path::Path) -> io::Result<()> {
    Ok(())
}

pub struct SplitPaths<'a>(!, PhantomData<&'a ()>);

pub fn split_paths(_unparsed: &OsStr) -> SplitPaths<'_> {
    panic!("unsupported")
}

impl<'a> Iterator for SplitPaths<'a> {
    type Item = PathBuf;
    fn next(&mut self) -> Option<PathBuf> {
        self.0
    }
}

#[derive(Debug)]
pub struct JoinPathsError;

pub fn join_paths<I, T>(_paths: I) -> Result<OsString, JoinPathsError>
where
    I: Iterator<Item = T>,
    T: AsRef<OsStr>,
{
    Err(JoinPathsError)
}

impl fmt::Display for JoinPathsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        "not supported on this platform yet".fmt(f)
    }
}

impl crate::error::Error for JoinPathsError {}

pub fn current_exe() -> io::Result<PathBuf> {
    Ok(PathBuf::from("clouds"))
}

pub fn temp_dir() -> PathBuf {
    PathBuf::from(".tmp")
}

pub fn home_dir() -> Option<PathBuf> {
    Some(PathBuf::from("."))
}
"#;

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let entries = fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", src.display()))?;
        let ty = entry.file_type().map_err(|e| format!("{}: {e}", src.display()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    Ok(())
}

fn rustc_sysroot() -> Result<PathBuf, String> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let output = Command::new(&rustc)
        .args(["--print", "sysroot"])
        .output()
        .map_err(|e| format!("{rustc} --print sysroot: {e}"))?;
    if !output.status.success() {
        return Err("rustc --print sysroot failed".to_string());
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(PathBuf::from(path))
}

fn prepare_patched_rust_src(target_dir: &Path) -> Result<PathBuf, String> {
    let sysroot = rustc_sysroot()?;
    let stock_src = sysroot.join("lib/rustlib/src/rust");
    if !stock_src.join("library/std/Cargo.toml").is_file() {
        return Err(format!(
            "rust-src not found at {}; run `rustup component add rust-src`",
            stock_src.display()
        ));
    }
    let patched_root = target_dir.join("clouds-rust-src");
    let marker = patched_root.join(PATCH_MARKER);
    if !marker.is_file() {
        println!(
            "xtask: copying rust-src to {} and applying Clouds WASM std hooks...",
            patched_root.display()
        );
        if patched_root.exists() {
            fs::remove_dir_all(&patched_root)
                .map_err(|e| format!("{}: {e}", patched_root.display()))?;
        }
        copy_dir_recursive(&stock_src, &patched_root)?;
    }

    let time_file = patched_root.join("library/std/src/sys/time/unsupported.rs");
    fs::write(&time_file, TIME_UNSUPPORTED_RS)
        .map_err(|e| format!("{}: {e}", time_file.display()))?;

    let fs_file = patched_root.join("library/std/src/sys/fs/unsupported.rs");
    fs::write(&fs_file, FS_UNSUPPORTED_RS)
        .map_err(|e| format!("{}: {e}", fs_file.display()))?;

    let paths_file = patched_root.join("library/std/src/sys/paths/unsupported.rs");
    fs::write(&paths_file, PATHS_UNSUPPORTED_RS)
        .map_err(|e| format!("{}: {e}", paths_file.display()))?;

    let scoped_src = stock_src.join("library/std/src/thread/scoped.rs");
    let scoped_dst = patched_root.join("library/std/src/thread/scoped.rs");
    let scoped_patched = patch_thread_scoped(
        &fs::read_to_string(&scoped_src).map_err(|e| format!("{}: {e}", scoped_src.display()))?,
    )?;
    fs::write(&scoped_dst, scoped_patched)
        .map_err(|e| format!("{}: {e}", scoped_dst.display()))?;

    let process_src = stock_src.join("library/std/src/sys/process/unsupported.rs");
    let process_dst = patched_root.join("library/std/src/sys/process/unsupported.rs");
    let process_patched = patch_exact(
        &fs::read_to_string(&process_src).map_err(|e| format!("{}: {e}", process_src.display()))?,
        "pub fn getpid() -> u32 {\n    panic!(\"no pids on this platform\")\n}",
        "pub fn getpid() -> u32 {\n    1\n}",
        "process/unsupported.rs",
    )?;
    fs::write(&process_dst, process_patched)
        .map_err(|e| format!("{}: {e}", process_dst.display()))?;

    let thread_src = stock_src.join("library/std/src/sys/thread/unsupported.rs");
    let thread_dst = patched_root.join("library/std/src/sys/thread/unsupported.rs");
    let thread_patched = patch_exact(
        &fs::read_to_string(&thread_src).map_err(|e| format!("{}: {e}", thread_src.display()))?,
        "pub fn sleep(_dur: Duration) {\n    panic!(\"can't sleep\");\n}",
        "pub fn sleep(_dur: Duration) {\n    // no-op on single-threaded wasm\n}",
        "thread/unsupported.rs",
    )?;
    fs::write(&thread_dst, thread_patched)
        .map_err(|e| format!("{}: {e}", thread_dst.display()))?;

    fs::write(&marker, b"1\n").map_err(|e| format!("{}: {e}", marker.display()))?;
    Ok(patched_root)
}

fn patch_exact(src: &str, from: &str, to: &str, label: &str) -> Result<String, String> {
    if !src.contains(from) {
        return Err(format!("could not patch {label}: missing `{from}`"));
    }
    Ok(src.replacen(from, to, 1))
}

fn patch_thread_scoped(src: &str) -> Result<String, String> {
    let mut out = src.to_string();
    let replacements = [
        (
            "pub struct ScopedJoinHandle<'scope, T>(JoinInner<'scope, T>);",
            "#[cfg(not(target_arch = \"wasm32\"))]\npub struct ScopedJoinHandle<'scope, T>(JoinInner<'scope, T>);\n#[cfg(target_arch = \"wasm32\")]\n#[stable(feature = \"scoped_threads\", since = \"1.63.0\")]\npub struct ScopedJoinHandle<'scope, T>(Result<T>, Thread, PhantomData<&'scope mut &'scope ()>);",
        ),
        (
            "        let Builder { name, stack_size, no_hooks } = self;\n        Ok(ScopedJoinHandle(unsafe {\n            spawn_unchecked(name, stack_size, no_hooks, Some(scope.data.clone()), f)\n        }?))",
            "        #[cfg(target_arch = \"wasm32\")]\n        {\n            let _ = self;\n            let res = catch_unwind(AssertUnwindSafe(f));\n            if res.is_err() {\n                scope.data.a_thread_panicked.store(true, Ordering::Relaxed);\n            }\n            Ok(ScopedJoinHandle(res, current_or_unnamed(), PhantomData))\n        }\n        #[cfg(not(target_arch = \"wasm32\"))]\n        {\n            let Builder { name, stack_size, no_hooks } = self;\n            Ok(ScopedJoinHandle(unsafe {\n                spawn_unchecked(name, stack_size, no_hooks, Some(scope.data.clone()), f)\n            }?))\n        }",
        ),
        (
            "    pub fn thread(&self) -> &Thread {\n        self.0.thread()\n    }",
            "    pub fn thread(&self) -> &Thread {\n        #[cfg(not(target_arch = \"wasm32\"))]\n        { self.0.thread() }\n        #[cfg(target_arch = \"wasm32\")]\n        { &self.1 }\n    }",
        ),
        (
            "    pub fn join(self) -> Result<T> {\n        self.0.join()\n    }",
            "    pub fn join(self) -> Result<T> {\n        #[cfg(not(target_arch = \"wasm32\"))]\n        { self.0.join() }\n        #[cfg(target_arch = \"wasm32\")]\n        { self.0 }\n    }",
        ),
        (
            "    pub fn is_finished(&self) -> bool {\n        self.0.is_finished()\n    }",
            "    pub fn is_finished(&self) -> bool {\n        #[cfg(not(target_arch = \"wasm32\"))]\n        { self.0.is_finished() }\n        #[cfg(target_arch = \"wasm32\")]\n        { true }\n    }",
        ),
    ];
    for (from, to) in replacements {
        if !out.contains(from) {
            return Err(format!("could not patch scoped.rs: missing `{from}`"));
        }
        out = out.replacen(from, to, 1);
    }
    Ok(out)
}

pub fn run() -> Result<(), String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent folder")?;
    let target_dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| repo.join("target"), PathBuf::from);
    let patched_src = prepare_patched_rust_src(&target_dir)?;

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(&cargo)
        .current_dir(repo)
        .env("RUSTC_BOOTSTRAP", "1")
        .env("__CARGO_TESTS_ONLY_SRC_ROOT", patched_src.join("library"))
        .args([
            "build",
            "--release",
            "-Z",
            "build-std=std,panic_abort",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            "clouds-wasm",
        ])
        .status()
        .map_err(|e| format!("{cargo} build: {e}"))?;
    if !status.success() {
        return Err("clouds-wasm build failed".to_string());
    }

    let wasm_in = target_dir.join("wasm32-unknown-unknown/release/clouds_wasm.wasm");
    let pkg_dir = target_dir.join("clouds-pkg");
    fs::create_dir_all(&pkg_dir).map_err(|e| format!("{}: {e}", pkg_dir.display()))?;

    let status = Command::new("wasm-bindgen")
        .current_dir(repo)
        .args([
            "--target",
            "web",
            "--out-dir",
            pkg_dir.to_str().ok_or("non-UTF-8 pkg_dir")?,
            wasm_in.to_str().ok_or("non-UTF-8 wasm_in")?,
        ])
        .status()
        .map_err(|e| format!("wasm-bindgen: {e}"))?;
    if !status.success() {
        return Err("wasm-bindgen failed".to_string());
    }

    fs::copy(pkg_dir.join("clouds_wasm.js"), repo.join("clouds.js"))
        .map_err(|e| format!("copy clouds.js: {e}"))?;
    fs::copy(
        pkg_dir.join("clouds_wasm_bg.wasm"),
        repo.join("clouds_bg.wasm"),
    )
    .map_err(|e| format!("copy clouds_bg.wasm: {e}"))?;
    println!("updated clouds.js and clouds_bg.wasm");
    Ok(())
}

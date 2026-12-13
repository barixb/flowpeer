use crate::{Result, StorageError};
use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata, OpenOptions},
    path::{Component, Path, PathBuf},
};

/// A checked root whose directory ancestry is held open on Windows without delete sharing.
/// This prevents an opened parent being swapped for a junction during a payload operation.
pub struct SafeRoot {
    path: PathBuf,
    _guards: Vec<File>,
}

impl SafeRoot {
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        let absolute = std::path::absolute(path.as_ref())?;
        let mut current = PathBuf::new();
        let mut guards = Vec::new();
        for component in absolute.components() {
            match component {
                Component::ParentDir => {
                    return Err(StorageError::UnsafePath(
                        "parent traversal in storage root".into(),
                    ));
                }
                Component::CurDir => continue,
                _ => current.push(component.as_os_str()),
            }
            if matches!(component, Component::Prefix(_)) {
                continue;
            }
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    reject_link(&metadata)?;
                    if !metadata.is_dir() {
                        return Err(StorageError::UnsafePath(
                            "root component is not a directory".into(),
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&current)?,
                Err(e) => return Err(e.into()),
            }
            guards.push(open_directory(&current)?);
        }
        let path = fs::canonicalize(&absolute)?;
        Ok(Self {
            path,
            _guards: guards,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Validates and locks all parent directories; final component is opened separately.
    pub(crate) fn prepare_file(
        &self,
        relative: &str,
        create_parents: bool,
    ) -> Result<(PathBuf, Vec<File>)> {
        let components = validate_relative_path(relative)?;
        let mut guards = Vec::new();
        let mut current = self.path.clone();
        for component in &components[..components.len() - 1] {
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    reject_link(&metadata)?;
                    if !metadata.is_dir() {
                        return Err(StorageError::UnsafePath(
                            "payload parent is not a directory".into(),
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && create_parents => {
                    fs::create_dir(&current)?
                }
                Err(e) => return Err(e.into()),
            }
            guards.push(open_directory(&current)?);
        }
        current.push(components.last().expect("validated path has component"));
        Ok((current, guards))
    }
}

/// Portable Windows filename policy, applied even on another OS.
/// Combining marks are refused rather than pretending std provides Unicode NFC normalization.
pub fn validate_relative_path(relative: &str) -> Result<Vec<String>> {
    if relative.is_empty()
        || relative.len() > 32700
        || relative.starts_with(['/', '\\'])
        || relative.contains(':')
        || relative.contains('\0')
    {
        return Err(StorageError::UnsafePath(
            "empty, rooted, long, ADS or drive-qualified path".into(),
        ));
    }
    let mut result = Vec::new();
    for component in relative.split(['/', '\\']) {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.ends_with(['.', ' '])
            || component.encode_utf16().count() > 255
        {
            return Err(StorageError::UnsafePath(
                "empty, traversal, trailing-dot/space or long component".into(),
            ));
        }
        if component.chars().any(|c| {
            c.is_control()
                || matches!(c, '<' | '>' | '"' | '|' | '?' | '*')
                || is_combining_or_bidi(c)
        }) {
            return Err(StorageError::UnsafePath(
                "forbidden filename characters or ambiguous Unicode".into(),
            ));
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches([' ', '.'])
            .to_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|tail| {
                matches!(
                    tail,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        if reserved {
            return Err(StorageError::UnsafePath(
                "reserved Windows device name".into(),
            ));
        }
        result.push(component.to_owned());
    }
    Ok(result)
}

/// Reject aliases and file-vs-directory collisions before creating any payload files.
pub fn validate_layout_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut files = BTreeSet::new();
    let mut directories = BTreeSet::new();
    for path in paths {
        let components = validate_relative_path(path)?;
        let mut key = String::new();
        for (index, component) in components.iter().enumerate() {
            if !key.is_empty() {
                key.push('/');
            }
            // Conservative Unicode uppercase folding may reject more than NTFS does.
            key.push_str(&component.to_uppercase());
            if index + 1 == components.len() {
                if files.contains(&key) || directories.contains(&key) {
                    return Err(StorageError::UnsafePath("colliding payload paths".into()));
                }
                files.insert(key.clone());
            } else {
                if files.contains(&key) {
                    return Err(StorageError::UnsafePath(
                        "payload file is also a parent directory".into(),
                    ));
                }
                directories.insert(key.clone());
            }
        }
    }
    Ok(())
}

fn is_combining_or_bidi(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069)
}

pub(crate) fn reject_link(metadata: &Metadata) -> Result<()> {
    if metadata.file_type().is_symlink() {
        return Err(StorageError::UnsafePath(
            "symbolic links are not allowed".into(),
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(StorageError::UnsafePath(
                "reparse points are not allowed".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn open_directory(path: &Path) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(path)?;
    let metadata = file.metadata()?;
    reject_link(&metadata)?;
    if !metadata.is_dir() {
        return Err(StorageError::UnsafePath(
            "opened directory changed type".into(),
        ));
    }
    Ok(file)
}
#[cfg(not(windows))]
fn open_directory(path: &Path) -> Result<File> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    reject_link(&metadata)?;
    if !metadata.is_dir() {
        return Err(StorageError::UnsafePath(
            "opened directory changed type".into(),
        ));
    }
    Ok(file)
}

pub(crate) fn open_payload(path: &Path, write: bool, create_new: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(write).create_new(create_new);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0x1 | 0x2).custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    reject_link(&metadata)?;
    if !metadata.is_file() {
        return Err(StorageError::UnsafePath(
            "payload target is not a regular file".into(),
        ));
    }
    // Hard links are refused on Windows: an authorized relative name must not alias an external file.
    #[cfg(windows)]
    reject_hardlink(&file)?;
    Ok(file)
}

/// Available bytes for the current process/user, including filesystem quotas.
/// This is a preflight observation, not a reservation against concurrent writers.
#[cfg(windows)]
pub(crate) fn available_space(path: &Path) -> Result<Option<u64>> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0;
    // SAFETY: the UTF-16 directory is NUL terminated and remains alive for the
    // synchronous call. The output pointer is valid; optional outputs are null.
    let result = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if result == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(Some(available))
}

#[cfg(not(windows))]
pub(crate) fn available_space(_path: &Path) -> Result<Option<u64>> {
    Ok(None)
}

#[cfg(windows)]
fn reject_hardlink(file: &File) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Information {
        attributes: u32,
        creation: FileTime,
        access: FileTime,
        write: FileTime,
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Information)
        -> i32;
    }
    let mut info = Information::default();
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if info.links != 1 {
        return Err(StorageError::UnsafePath(
            "payload hard links are not allowed".into(),
        ));
    }
    Ok(())
}

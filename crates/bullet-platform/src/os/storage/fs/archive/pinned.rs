use std::fs::File;
use std::path::Path;

#[cfg(windows)]
use tracing::warn;

use crate::error::PlatformError;

#[cfg(windows)]
fn resolve_handle_path(file: &File) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW,
        VOLUME_NAME_DOS, VOLUME_NAME_NT,
    };

    let handle = HANDLE(file.as_raw_handle() as _);
    let mut buffer = [0u16; 1024];
    for volume_flag in [VOLUME_NAME_DOS, VOLUME_NAME_NT] {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | volume_flag.0);
        let len = unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, flags) };
        if len > 0 && (len as usize) < buffer.len() {
            return Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..len as usize],
            )));
        }
    }
    None
}

#[cfg(windows)]
pub(super) fn open_pinned_root(
    dest_dir: &Path,
) -> Result<(File, std::path::PathBuf), PlatformError> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    let root_file = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dest_dir)
        .map_err(|source| PlatformError::Io {
            context: format!(
                "failed to open pinned destination directory '{}'",
                dest_dir.display()
            ),
            source,
        })?;
    let canonical_dest = resolve_handle_path(&root_file).ok_or_else(|| {
        PlatformError::Security(format!(
            "could not resolve final path of destination directory '{}'",
            dest_dir.display()
        ))
    })?;
    Ok((root_file, canonical_dest))
}

#[cfg(not(windows))]
pub(super) fn open_pinned_root(
    dest_dir: &Path,
) -> Result<(File, std::path::PathBuf), PlatformError> {
    let canonical_dest = dest_dir.canonicalize().map_err(|e| PlatformError::Io {
        context: format!(
            "failed to canonicalize destination directory '{}'",
            dest_dir.display()
        ),
        source: e,
    })?;
    let root_file = File::open(dest_dir).map_err(|source| PlatformError::Io {
        context: format!(
            "failed to open destination directory '{}'",
            dest_dir.display()
        ),
        source,
    })?;
    Ok((root_file, canonical_dest))
}

#[cfg(windows)]
pub(super) fn verify_handle_within_root(
    file: &File,
    canonical_dest: &Path,
    entry: &Path,
) -> Result<(), PlatformError> {
    let Some(final_path) = resolve_handle_path(file) else {
        warn!(entry = %entry.display(), "Refused an archive entry whose final path cannot be resolved");
        return Err(PlatformError::Security(
            "could not resolve final path of created file to verify reparse point safety".into(),
        ));
    };
    if !final_path.starts_with(canonical_dest) {
        warn!(
            entry = %entry.display(),
            final_path = %final_path.display(),
            root = %canonical_dest.display(),
            "Refused an archive entry that resolved outside the extraction root"
        );
        return Err(PlatformError::Security(format!(
            "created file '{}' escaped destination root '{}' via reparse point (TOCTOU violation)",
            final_path.display(),
            canonical_dest.display()
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn verify_handle_within_root(
    _file: &File,
    _canonical_dest: &Path,
    _entry: &Path,
) -> Result<(), PlatformError> {
    Ok(())
}

#[cfg(windows)]
pub(super) fn discard_partial(file: File) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };

    let handle = HANDLE(file.as_raw_handle() as _);
    let mut disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    let result = unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            &mut disposition as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };

    if let Err(e) = result {
        warn!(
            path = ?resolve_handle_path(&file),
            error = %e,
            "Could not mark partial file for deletion by handle; dropping handle without unsafe path removal fallback"
        );
    }
    drop(file);
}

#[cfg(not(windows))]
pub(super) fn discard_partial(file: File) {
    drop(file);
}

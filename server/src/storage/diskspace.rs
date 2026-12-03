//! Reports the free space of the filesystem holding the database.
use std::path::Path;

/// Bytes available to this process on the filesystem that holds `path`.
///
/// Maintenance checks this before rewriting the file: `DROP TABLE` and `VACUUM`
/// both need room for a copy, and running out of space mid-rewrite leaves a
/// database that cannot be opened.
///
/// Darwin declares the `statvfs` fields as 32-bit and Linux as 64-bit, so the
/// widening cast clippy flags on this target is required on the other.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub(crate) fn available_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` only writes into the struct we hand it, and the path is
    // a NUL-terminated copy that outlives the call.
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: `statvfs` returned 0, so it initialized the struct.
    let stats = unsafe { stats.assume_init() };
    let block_size = (stats.f_frsize as u64).max(1);
    Some((stats.f_bavail as u64).saturating_mul(block_size))
}

#[cfg(windows)]
pub(crate) fn available_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut buffer: Vec<u16> = path.as_os_str().encode_wide().collect();
    buffer.push(0);
    let mut available = 0u64;
    // SAFETY: the path is NUL-terminated and `available` is a valid out pointer.
    let result = unsafe {
        GetDiskFreeSpaceExW(
            buffer.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut available,
        )
    };
    (result != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn available_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Total capacity of the filesystem that holds `path`.
///
/// The quota suggestion is a fraction of capacity, so a machine whose free
/// space is reported correctly but whose size is not would get a suggestion
/// derived from the floor only.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub(crate) fn total_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` only writes into the struct we hand it, and the path is
    // a NUL-terminated copy that outlives the call.
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: `statvfs` returned 0, so it initialized the struct.
    let stats = unsafe { stats.assume_init() };
    let block_size = (stats.f_frsize as u64).max(1);
    Some((stats.f_blocks as u64).saturating_mul(block_size))
}

#[cfg(windows)]
pub(crate) fn total_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut buffer: Vec<u16> = path.as_os_str().encode_wide().collect();
    buffer.push(0);
    let mut total = 0u64;
    // SAFETY: the path is NUL-terminated and `total` is a valid out pointer.
    let result = unsafe {
        GetDiskFreeSpaceExW(
            buffer.as_ptr(),
            std::ptr::null_mut(),
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (result != 0).then_some(total)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn total_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::available_bytes;

    #[test]
    fn reports_some_free_space_for_an_existing_directory() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            available_bytes(directory.path()).is_some_and(|bytes| bytes > 0),
            "an existing mount must report its free space"
        );
    }
}

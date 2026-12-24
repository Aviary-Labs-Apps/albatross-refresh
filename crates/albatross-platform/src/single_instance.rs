//! Single-instance lock enforcement (task 05).
//!
//! Windows: a named mutex. Linux: a lockfile in
//! `$XDG_RUNTIME_DIR` (falling back to the temp directory).
//!
//! `try_acquire` returns `Ok(true)` when this process is the first
//! instance and `Ok(false)` when another instance already holds the
//! lock.

use crate::PlatformError;

/// Try to acquire the single-instance lock (Windows named mutex).
#[cfg(target_os = "windows")]
pub fn try_acquire() -> Result<bool, PlatformError> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::CreateMutexW;

    fn wide_ptr(s: &str) -> windows_sys::core::PCWSTR {
        let mut buf: Vec<u16> = s.encode_utf16().collect();
        buf.push(0);
        let ptr: *const u16 = buf.as_ptr();
        std::mem::forget(buf);
        ptr
    }

    // SAFETY: the arguments are valid for the duration of the call.
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide_ptr("Albatross")) };
    let _ = handle;
    let last_error = unsafe { GetLastError() };
    if last_error == windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS {
        Ok(false)
    } else {
        Ok(true)
    }
}

/// Try to acquire the single-instance lock (Linux lockfile).
#[cfg(target_os = "linux")]
pub fn try_acquire() -> Result<bool, PlatformError> {
    fn lock_path() -> std::path::PathBuf {
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(dir) if !dir.is_empty() => std::path::PathBuf::from(dir).join("albatross.lock"),
            _ => std::env::temp_dir().join("albatross.lock"),
        }
    }

    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock_path())
    {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(PlatformError::Invalid(err.to_string())),
    }
}

/// Stub for platforms without a dedicated single-instance mechanism.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn try_acquire() -> Result<bool, PlatformError> {
    Ok(true)
}

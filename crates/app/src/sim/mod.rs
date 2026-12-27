//! Desktop simulator support (Linux, Windows; the `sim` feature only, the TV build never compiles this).
//!
//! The same app runs in a 1920x1080 SDL window on desktop OpenGL: `gl` forwards the GLES2 entry
//! points, `player` replaces the webOS media pipeline with a fake clock, `remote` serves the key
//! channel on localhost TCP, `shot` writes screenshots. `ls2`/`wl` (the stand-ins for the TV's
//! luna-service2 and Wayland modules) are mounted in their place from `main.rs`.

#[cfg(windows)]
pub mod gl;
pub mod demo;
pub mod player;
pub mod shot;

/// The data dir (token, accounts, settings) and runtime root: `YTNATIVE_SIM_DATA`, else
/// `%LOCALAPPDATA%\YouTube Ultra`, else `~/.local/share/YouTube Ultra`.
pub fn base_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("YTNATIVE_SIM_DATA") {
        return d.into();
    }
    let home = || std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share").into_os_string());
    let base = std::env::var_os("LOCALAPPDATA").or_else(home).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(crate::flavor::NAME)
}

/// Local time offset from UTC in seconds.
#[cfg(unix)]
pub fn local_offset_secs() -> i64 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() { 0 } else { tm.tm_gmtoff as i64 }
    }
}

/// Local time offset from UTC in seconds (the MSVC CRT has no `tm_gmtoff`).
#[cfg(windows)]
pub fn local_offset_secs() -> i64 {
    extern "C" {
        fn _localtime64_s(out: *mut libc::tm, t: *const i64) -> i32;
        fn _mkgmtime64(t: *mut libc::tm) -> i64;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if _localtime64_s(&mut tm, &now) != 0 {
            return 0;
        }
        let as_utc = _mkgmtime64(&mut tm);
        if as_utc == -1 {
            0
        } else {
            as_utc - now
        }
    }
}

//! macOS's part of `confined`: a sandbox that denies everything it judges.

use std::ffi::{CStr, c_char, c_int};

/// The sandbox's profile, in the system's own language for one: nothing is allowed. What is open stays open, and memory
/// is no question of the sandbox's, so drawing goes on.
const PROFILE: &CStr = c"(version 1)(deny default)";

// SAFETY: sandbox_init is libSystem's, declared as <sandbox.h> has it.
#[allow(unsafe_code)]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
}

/// Confine this process, as `confined` says; the first step that fails says which.
pub fn confine() -> Result<(), &'static str> {
    // In this order: the list of what is open is a folder's, which the sandbox denies, and the sandbox is made with
    // files of the system's, which the limits deny.
    close_the_rest()?;
    sandbox()?;
    super::limit()
}

/// Put this process in the sandbox `PROFILE` says, for good.
pub(super) fn sandbox() -> Result<(), &'static str> {
    let mut error = std::ptr::null_mut();
    // SAFETY: the profile is a static string that ends in a nul, flags of 0 say it is a profile and not the name of one,
    // and `error` lives on this stack frame for the call. What it is set to is not read, nor freed: the child ends.
    #[allow(unsafe_code)]
    let set = unsafe { sandbox_init(PROFILE.as_ptr(), 0, &mut error) };
    if set == 0 { Ok(()) } else { Err("sandbox_init") }
}

/// Close every descriptor but standard input, output and error. macOS closes no range of them at once, so each is
/// named by `/dev/fd`, the folder's own among them, which is closed already by then.
pub(super) fn close_the_rest() -> Result<(), &'static str> {
    let listed = std::fs::read_dir("/dev/fd").map_err(|_| "/dev/fd")?;
    let open: Vec<c_int> =
        listed.map(|entry| entry.ok()?.file_name().to_str()?.parse().ok()).collect::<Option<_>>().ok_or("/dev/fd")?;
    for fd in open.into_iter().filter(|fd| *fd > 2) {
        // SAFETY: close takes a plain integer and touches no memory of this process; nothing in this process uses a
        // descriptor from 3 up past this point.
        #[allow(unsafe_code)]
        unsafe {
            libc::close(fd);
        }
    }
    Ok(())
}

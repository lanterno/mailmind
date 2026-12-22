//! The child that draws a PDF, confined once it has read its PDF and before it decodes a byte of it.
//!
//! hayro's libraries decode a stranger's bytes with unsafe code (zune-jpeg's SIMD, zlib-rs, hayro-syntax), so a flaw
//! in one could run that stranger's code as the server's user, who can read every person's data and the install's key.
//! Confined, the child is left only its memory and the pipes it answers on:
//!
//! - every descriptor past standard input, output and error is closed, whatever the server left open, and none can be
//!   opened again (`RLIMIT_NOFILE`), nor a file written (`RLIMIT_FSIZE`), nor a process started (`RLIMIT_NPROC`);
//! - on Linux a seccomp filter allows only the system calls drawing makes (`linux::ALLOWED`), and a write only to
//!   standard output and error; any other ends the child at once. With no `open`, `socket` or `execve` among them, no
//!   file, no network and no other program can be reached, and a call the filter doesn't know, one a newer kernel
//!   added, is refused;
//! - on macOS a sandbox denies all that a sandbox can (`macos::PROFILE`): a file, the network, another program or
//!   process, a service of the system's. What is denied fails, and the child goes on.
//!
//! A child that can't be confined draws nothing and says so by its exit (`UNCONFINED`): a PDF is never decoded
//! unconfined.
//!
//! On Linux it is built for glibc's, as `mailmind-server` is: `setrlimit`'s resource is glibc's type.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;

pub use system::confine;

/// What names a resource to `setrlimit`.
#[cfg(target_os = "linux")]
type Resource = libc::__rlimit_resource_t;
#[cfg(target_os = "macos")]
type Resource = libc::c_int;

/// No descriptor opened, no file written, no process started and no core dumped from here on.
fn limit() -> Result<(), &'static str> {
    [libc::RLIMIT_NOFILE, libc::RLIMIT_FSIZE, libc::RLIMIT_NPROC, libc::RLIMIT_CORE].into_iter().try_for_each(none_of)
}

/// No more of `resource` than the process holds: a limit of nothing, soft and hard.
fn none_of(resource: Resource) -> Result<(), &'static str> {
    let nothing = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: setrlimit reads the one rlimit it is handed, which lives on this stack frame for the call.
    #[allow(unsafe_code)]
    let set = unsafe { libc::setrlimit(resource, &nothing) };
    if set == 0 { Ok(()) } else { Err("setrlimit") }
}

#[cfg(test)]
mod tests;

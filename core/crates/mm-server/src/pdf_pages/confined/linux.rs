//! Linux's part of `confined`: a seccomp filter.

use std::collections::BTreeMap;

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule, TargetArch,
};

/// The system calls drawing makes once the PDF is read: memory, a lock where the allocator takes one, the clock and
/// random bytes the standard library may ask, and what a panic or an allocation past `MEMORY` needs to end the child
/// (its signal's mask and handler, and `tgkill` to itself). `write` is held to standard output and error, apart.
const ALLOWED: [libc::c_long; 20] = [
    libc::SYS_brk,
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_mprotect,
    libc::SYS_madvise,
    libc::SYS_futex,
    libc::SYS_close,
    libc::SYS_clock_gettime,
    libc::SYS_getrandom,
    libc::SYS_sched_yield,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigaction,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_getpid,
    libc::SYS_gettid,
    libc::SYS_tgkill,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

/// Confine this process, as `confined` says; the first step that fails says which.
pub fn confine() -> Result<(), &'static str> {
    // Built before any limit, as it allocates.
    let filter = filter()?;
    close_the_rest()?;
    super::limit()?;
    seccompiler::apply_filter(&filter).map_err(|_| "seccomp")
}

/// The seccomp filter, for the architecture this program was built for.
fn filter() -> Result<BpfProgram, &'static str> {
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(|_| "arch")?;
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = ALLOWED.iter().map(|call| (*call, Vec::new())).collect();
    let to = |fd: u64| {
        SeccompCondition::new(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, fd)
            .and_then(|on| SeccompRule::new(vec![on]))
    };
    rules.insert(libc::SYS_write, vec![to(1).map_err(|_| "rule")?, to(2).map_err(|_| "rule")?]);
    let filter =
        SeccompFilter::new(rules, SeccompAction::KillProcess, SeccompAction::Allow, arch).map_err(|_| "filter")?;
    filter.try_into().map_err(|_| "filter")
}

/// Close every descriptor but standard input, output and error.
pub(super) fn close_the_rest() -> Result<(), &'static str> {
    // SAFETY: close_range takes three plain integers and touches no memory of this process; it closes descriptors from
    // 3 up, none of which anything in this process uses past this point.
    #[allow(unsafe_code)]
    let closed = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
    if closed == 0 { Ok(()) } else { Err("close_range") }
}

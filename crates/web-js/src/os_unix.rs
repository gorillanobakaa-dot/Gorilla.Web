//! Linux and macOS: the child starts with no environment and restricts itself before it reads
//! anything. Linux: a seccomp filter that allows only memory, time, and reading and writing the
//! handles it already has. macOS: `sandbox_init` with a profile that denies everything. Other
//! systems: no restriction is known here, so the child refuses and scripts are not run.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
pub const MEANS: &str = "seccomp filter: no new files, sockets, processes or threads";
#[cfg(target_os = "macos")]
pub const MEANS: &str = "sandbox_init profile that denies everything";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub const MEANS: &str = "none: scripts are not run on this system";

pub struct Process(std::process::Child);

impl Process {
    pub fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn spawn(program: &Path, verb: &str, _memory: usize) -> Result<(Process, Box<dyn Write + Send>, Box<dyn Read + Send>), String> {
    let mut child = Command::new(program)
        .arg(verb)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("start: {e}"))?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("no pipes".into());
    };
    Ok((Process(child), Box::new(input), Box::new(output)))
}

fn limit(resource: i32, value: u64) {
    let both = libc::rlimit { rlim_cur: value as libc::rlim_t, rlim_max: value as libc::rlim_t };
    // A limit the system refuses leaves the engine's own memory limit.
    unsafe { libc::setrlimit(resource as _, &both) };
}

#[cfg(target_os = "linux")]
pub fn restrict(memory: usize) -> Result<(), String> {
    limit(libc::RLIMIT_CORE as i32, 0);
    limit(libc::RLIMIT_AS as i32, memory as u64);
    seccomp()
}

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn seccomp() -> Result<(), String> {
    use libc::{sock_filter, sock_fprog};

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;
    const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
    const IF_EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
    const RETURN: u16 = 0x06; // BPF_RET | BPF_K
    const ALLOW: u32 = 0x7FFF_0000;
    const KILL: u32 = 0x8000_0000;
    const REFUSE: u32 = 0x0005_0000 | libc::EPERM as u32;

    let allowed: &[libc::c_long] = &[
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_lseek,
        libc::SYS_ppoll,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_poll,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_clock_gettime,
        libc::SYS_clock_getres,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_gettimeofday,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_set_robust_list,
        libc::SYS_membarrier,
        libc::SYS_restart_syscall,
    ];

    let step = |code: u16, jt: u8, jf: u8, k: u32| sock_filter { code, jt, jf, k };
    // The call's number is at offset 0 of the data, the architecture at offset 4.
    let mut filter = vec![step(LOAD, 0, 0, 4), step(IF_EQUAL, 1, 0, ARCH), step(RETURN, 0, 0, KILL), step(LOAD, 0, 0, 0)];
    for &number in allowed {
        filter.push(step(IF_EQUAL, 0, 1, number as u32));
        filter.push(step(RETURN, 0, 0, ALLOW));
    }
    filter.push(step(RETURN, 0, 0, REFUSE));
    let program = sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };

    // SECCOMP_SET_MODE_FILTER with SECCOMP_FILTER_FLAG_TSYNC: every thread of the process.
    let done = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 && libc::syscall(libc::SYS_seccomp, 1u32, 1u32, &raw const program) == 0
    };
    if done {
        Ok(())
    } else {
        Err(format!("seccomp not available: {}", std::io::Error::last_os_error()))
    }
}

#[cfg(all(target_os = "linux", not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
fn seccomp() -> Result<(), String> {
    Err("no system call filter for this processor".into())
}

#[cfg(target_os = "macos")]
pub fn restrict(_memory: usize) -> Result<(), String> {
    extern "C" {
        fn sandbox_init(profile: *const libc::c_char, flags: u64, error: *mut *mut libc::c_char) -> libc::c_int;
    }
    limit(libc::RLIMIT_CORE as i32, 0);
    let mut error = std::ptr::null_mut();
    // Deprecated by Apple but present; if it fails, scripts are not run.
    if unsafe { sandbox_init(c"(version 1)(deny default)".as_ptr(), 0, &mut error) } == 0 {
        Ok(())
    } else {
        Err("sandbox_init failed".into())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn restrict(_memory: usize) -> Result<(), String> {
    limit(libc::RLIMIT_CORE as i32, 0);
    Err("no restriction is available on this system".into())
}

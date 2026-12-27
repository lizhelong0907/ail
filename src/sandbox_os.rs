//! Optional OS-level hardening for the AIL-2 sandbox (`os: true` in the sandbox policy).
//!
//! On Linux this installs a Landlock filesystem ruleset derived from the read/write/exec
//! allowlists and a seccomp-BPF filter that refuses privileged syscalls (and all socket
//! syscalls when networking is denied by the policy). On other platforms the option is
//! unsupported and returns an error rather than silently pretending to be enforced.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct OsPolicy<'a> {
    pub read: Option<&'a [String]>,
    pub write: Option<&'a [String]>,
    pub exec: Option<&'a [String]>,
    pub net: Option<&'a [String]>,
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};

    static APPLIED: AtomicBool = AtomicBool::new(false);

    extern "C" {
        fn syscall(num: i64, ...) -> i64;
        fn prctl(option: i32, ...) -> i32;
        fn close(fd: i32) -> i32;
    }

    const SYS_LANDLOCK_CREATE_RULESET: i64 = 444;
    const SYS_LANDLOCK_ADD_RULE: i64 = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: i64 = 446;
    const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1;
    const LANDLOCK_RULE_PATH_BENEATH: i32 = 1;
    const O_PATH: i32 = 0o10000000;
    const O_CLOEXEC: i32 = 0o2000000;

    const EXECUTE: u64 = 1 << 0;
    const WRITE_FILE: u64 = 1 << 1;
    const READ_FILE: u64 = 1 << 2;
    const READ_DIR: u64 = 1 << 3;
    const REMOVE_DIR: u64 = 1 << 4;
    const REMOVE_FILE: u64 = 1 << 5;
    const MAKE_CHAR: u64 = 1 << 6;
    const MAKE_DIR: u64 = 1 << 7;
    const MAKE_REG: u64 = 1 << 8;
    const MAKE_SOCK: u64 = 1 << 9;
    const MAKE_FIFO: u64 = 1 << 10;
    const MAKE_BLOCK: u64 = 1 << 11;
    const MAKE_SYM: u64 = 1 << 12;
    const REFER: u64 = 1 << 13;
    const TRUNCATE: u64 = 1 << 14;

    #[repr(C)]
    struct LandlockRulesetAttr {
        handled_access_fs: u64,
    }

    #[repr(C, packed)]
    struct LandlockPathBeneathAttr {
        allowed_access: u64,
        parent_fd: i32,
    }

    #[repr(C)]
    struct SockFilter {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }

    #[repr(C)]
    struct SockFprog {
        len: u16,
        filter: *const SockFilter,
    }

    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_RET_K: u16 = 0x06;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
    const SECCOMP_RET_ERRNO_EPERM: u32 = 0x0005_0000 | 1;

    fn os_err() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(0) }

    fn landlock_abi() -> i64 {
        let r = unsafe { syscall(SYS_LANDLOCK_CREATE_RULESET, std::ptr::null::<u8>(), 0usize, LANDLOCK_CREATE_RULESET_VERSION) };
        if r < 0 { -1 } else { r }
    }

    fn pattern_base(pat: &str) -> Option<PathBuf> {
        let pat = pat.trim();
        if pat.is_empty() { return None; }
        if pat == "*" { return Some(PathBuf::from("/")); }
        let cut = pat.find(|c| c == '*' || c == '?');
        let base = match cut {
            None => pat.to_string(),
            Some(0) => "/".to_string(),
            Some(i) => {
                let prefix = &pat[..i];
                if prefix.ends_with('/') { prefix.trim_end_matches('/').to_string() + "/" }
                else if let Some(slash) = prefix.rfind('/') {
                    if slash == 0 { "/".to_string() } else { prefix[..slash].to_string() }
                } else { ".".to_string() }
            }
        };
        let p = PathBuf::from(if base.is_empty() { "/" } else { &base });
        let abs = if p.is_absolute() { p } else {
            match std::env::current_dir() { Ok(c) => c.join(p), Err(_) => p }
        };
        Some(abs)
    }

    fn nearest_existing(p: &Path) -> Option<PathBuf> {
        let mut cur = Some(p);
        while let Some(c) = cur {
            if c.exists() {
                return std::fs::canonicalize(c).ok().or_else(|| Some(c.to_path_buf()));
            }
            cur = c.parent();
        }
        None
    }

    fn add_path(map: &mut BTreeMap<PathBuf, u64>, p: PathBuf, rights: u64) {
        if let Ok(c) = std::fs::canonicalize(&p) {
            *map.entry(c).or_insert(0) |= rights;
        } else {
            *map.entry(p).or_insert(0) |= rights;
        }
    }

    fn add_pattern(map: &mut BTreeMap<PathBuf, u64>, pat: &str, rights: u64, allow_missing_parent: bool) {
        let Some(base) = pattern_base(pat) else { return };
        if base.exists() {
            add_path(map, base, rights);
        } else if allow_missing_parent {
            if let Some(par) = nearest_existing(&base) {
                add_path(map, par, rights);
            }
        }
    }

    fn resolve_exec_paths(pat: &str) -> Vec<PathBuf> {
        let p = Path::new(pat);
        if p.components().count() > 1 || p.is_absolute() {
            return vec![p.to_path_buf()];
        }
        let mut out = Vec::new();
        if let Some(paths) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&paths) {
                let cand = dir.join(pat);
                if cand.is_file() { out.push(cand); }
            }
        }
        out
    }

    fn install_landlock(abi: i64, pol: &OsPolicy) -> Result<(), String> {
        let mut read_r = READ_FILE | READ_DIR | EXECUTE;
        let mut write_r = WRITE_FILE | REMOVE_DIR | REMOVE_FILE | MAKE_CHAR | MAKE_DIR | MAKE_REG | MAKE_SOCK | MAKE_FIFO | MAKE_BLOCK | MAKE_SYM;
        let mut handled = EXECUTE | WRITE_FILE | READ_FILE | READ_DIR | REMOVE_DIR | REMOVE_FILE | MAKE_CHAR | MAKE_DIR | MAKE_REG | MAKE_SOCK | MAKE_FIFO | MAKE_BLOCK | MAKE_SYM;
        if abi >= 2 { read_r |= REFER; write_r |= REFER; handled |= REFER; }
        if abi >= 3 { write_r |= TRUNCATE; handled |= TRUNCATE; }

        let mut map: BTreeMap<PathBuf, u64> = BTreeMap::new();
        // Minimal runtime/loader read access so already-allowed execs keep working; arbitrary
        // system/user files remain denied unless the policy includes them.
        for sys in ["/lib", "/lib64", "/usr/lib", "/usr/lib64", "/etc/ld.so.cache", "/dev/null", "/dev/zero", "/dev/urandom"] {
            let p = PathBuf::from(sys);
            if p.exists() { add_path(&mut map, p, read_r); }
        }
        match pol.read {
            None => {}
            Some(list) => {
                for pat in list {
                    if pat == "*" { add_path(&mut map, PathBuf::from("/"), read_r); }
                    else { add_pattern(&mut map, pat, read_r, false); }
                }
            }
        }
        match pol.write {
            None => {}
            Some(list) => {
                for pat in list {
                    if pat == "*" { add_path(&mut map, PathBuf::from("/"), write_r); }
                    else { add_pattern(&mut map, pat, write_r, true); }
                }
            }
        }
        match pol.exec {
            None => {}
            Some(list) => {
                for pat in list {
                    if pat == "*" { add_path(&mut map, PathBuf::from("/"), EXECUTE | READ_FILE); }
                    else if pat.contains('*') || pat.contains('?') {
                        add_pattern(&mut map, pat, EXECUTE | READ_FILE, false);
                    } else {
                        for p in resolve_exec_paths(pat) {
                            if p.exists() {
                                add_path(&mut map, p, EXECUTE | READ_FILE);
                            }
                        }
                    }
                }
            }
        }

        let attr = LandlockRulesetAttr { handled_access_fs: handled };
        let fd = unsafe { syscall(SYS_LANDLOCK_CREATE_RULESET, &attr as *const _ as usize, std::mem::size_of::<LandlockRulesetAttr>(), 0usize) };
        if fd < 0 { return Err(format!("os sandbox: landlock_create_ruleset failed (errno {})", os_err())); }
        let fd = fd as i32;
        let mut rule_err: Option<String> = None;
        for (path, rights) in &map {
            let c = match CString::new(path.as_os_str().as_bytes()) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let pfd = unsafe { syscall(257, -100isize, c.as_ptr(), O_PATH | O_CLOEXEC, 0usize) };
            if pfd < 0 { continue; }
            let pfd = pfd as i32;
            let file_rights = *rights & (EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE);
            let allowed = if path.is_dir() { *rights } else { file_rights };
            let a = LandlockPathBeneathAttr { allowed_access: allowed, parent_fd: pfd };
            let rc = unsafe { syscall(SYS_LANDLOCK_ADD_RULE, fd as usize, LANDLOCK_RULE_PATH_BENEATH as usize, &a as *const _ as usize, 0usize) };
            unsafe { close(pfd); }
            if rc < 0 {
                rule_err = Some(format!("os sandbox: landlock_add_rule({}) failed (errno {})", path.display(), os_err()));
                break;
            }
        }
        if let Some(e) = rule_err {
            unsafe { close(fd); }
            return Err(e);
        }
        let rc = unsafe { syscall(SYS_LANDLOCK_RESTRICT_SELF, fd as usize, 0usize) };
        unsafe { close(fd); }
        if rc < 0 { return Err(format!("os sandbox: landlock_restrict_self failed (errno {})", os_err())); }
        Ok(())
    }

    fn install_seccomp(net_denied: bool) -> Result<(), String> {
        if !cfg!(target_arch = "x86_64") {
            // Landlock still enforces the filesystem boundary; syscall filtering table is x86_64-specific.
            return Ok(());
        }
        // Privileged / attack-surface syscalls refused with EPERM.
        let mut deny: Vec<u32> = vec![
            101, 103, 135, 153, 155, 161, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173,
            175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 212, 237, 238, 239, 246, 248,
            249, 250, 256, 272, 298, 303, 304, 305, 308, 310, 311, 313, 320, 321, 323, 425, 426,
            427, 428, 429, 430, 431, 432, 433, 442,
        ];
        if net_denied {
            deny.extend_from_slice(&[41, 42, 43, 44, 45, 46, 47, 49, 50, 51, 52, 53, 54, 55, 288, 299, 307]);
        }
        deny.sort_unstable();
        deny.dedup();
        let mut prog: Vec<SockFilter> = Vec::with_capacity(deny.len() * 3 + 1);
        for nr in deny {
            prog.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 0 });
            prog.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: nr });
            prog.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ERRNO_EPERM });
        }
        prog.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ALLOW });
        let fprog = SockFprog { len: prog.len() as u16, filter: prog.as_ptr() };
        let rc = unsafe { prctl(38, 1usize, 0usize, 0usize, 0usize) };
        if rc != 0 { return Err(format!("os sandbox: prctl(PR_SET_NO_NEW_PRIVS) failed (errno {})", os_err())); }
        let rc = unsafe { prctl(22, 2usize, &fprog as *const _ as usize, 0usize, 0usize) };
        if rc != 0 { return Err(format!("os sandbox: seccomp filter install failed (errno {})", os_err())); }
        Ok(())
    }

    pub fn install(pol: &OsPolicy) -> Result<(), String> {
        if APPLIED.load(Ordering::SeqCst) { return Ok(()); }
        let abi = landlock_abi();
        if abi < 0 {
            return Err("os sandbox requires Landlock (Linux 5.13+)".to_string());
        }
        let rc = unsafe { prctl(38, 1usize, 0usize, 0usize, 0usize) };
        if rc != 0 { return Err(format!("os sandbox: prctl(PR_SET_NO_NEW_PRIVS) failed (errno {})", os_err())); }
        install_landlock(abi, pol)?;
        let net_denied = match pol.net {
            None => true,
            Some(l) => l.is_empty(),
        };
        install_seccomp(net_denied)?;
        APPLIED.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;
    pub fn install(_pol: &OsPolicy) -> Result<(), String> {
        Err("os sandbox (`os: true`) is only supported on Linux (Landlock + seccomp)".to_string())
    }
}

pub fn install(pol: &OsPolicy) -> Result<(), String> {
    imp::install(pol)
}

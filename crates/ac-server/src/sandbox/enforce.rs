//! Assemble capabilities in the single-threaded exec child. No command from
//! a project may run until both filesystem and network enforcement succeed.
use std::path::Path;

use nono::{AccessMode, CapabilitySet, FsCapability, Sandbox};

use super::{DirectoryAccess, Error, Restrictions};
use crate::config::nono::access::Kind;
use AccessMode::{Read, ReadWrite, Write};

const RUNTIME: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
    "/usr/local/lib",
    "/usr/share",
    "/etc/ld.so.cache",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/etc/nsswitch.conf",
    "/etc/ssl",
    "/etc/pki",
    "/etc/ca-certificates",
    "/etc/localtime",
    "/etc/passwd",
    "/etc/group",
    "/etc/os-release",
    "/dev/urandom",
    "/dev/random",
    "/dev/zero",
    "/proc/cpuinfo",
    "/proc/meminfo",
    #[cfg(target_os = "macos")]
    "/System/Library",
    #[cfg(target_os = "macos")]
    "/usr/libexec",
];

fn grant(
    caps: &mut CapabilitySet,
    path: &Path,
    file: bool,
    mode: AccessMode,
    exact: bool,
) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::Path);
    }
    let cap = if file {
        FsCapability::new_file(path, mode)
    } else {
        FsCapability::new_dir(path, mode)
    }
    .map_err(|_| Error::Path)?;
    if cap.resolved.parent().is_none() || (exact && cap.resolved.as_os_str() != path.as_os_str()) {
        return Err(Error::Path);
    }
    caps.add_fs(cap);
    Ok(())
}

impl Restrictions {
    /// Must only be called inside the disposable exec child. The current
    /// thread and all future descendants receive irreversible restrictions.
    pub fn enforce(self, scratch: &Path) -> Result<(), Error> {
        if !Sandbox::is_supported() {
            return Err(Error::Enforcement);
        }
        let caps = self.capabilities(scratch)?;
        #[cfg(target_os = "linux")]
        {
            use nono::sandbox::{SeccompNetFallback, SeccompOpts};
            let fallback = Sandbox::apply_seccomp(&caps, SeccompOpts::network_baseline())
                .map_err(|_| Error::Enforcement)?;
            // ProxyOnly fallback requires a separate seccomp notification
            // broker. Never continue with only the filesystem filter active.
            if matches!(fallback, SeccompNetFallback::ProxyOnly { .. }) {
                return Err(Error::Enforcement);
            }
        }
        #[cfg(target_os = "macos")]
        Sandbox::apply_auto(&caps).map_err(|_| Error::Enforcement)?;
        Ok(())
    }

    fn capabilities(self, scratch: &Path) -> Result<CapabilitySet, Error> {
        let mut caps = CapabilitySet::new();
        for path in RUNTIME.iter().map(Path::new).filter(|p| p.exists()) {
            grant(&mut caps, path, !path.is_dir(), Read, false)?;
        }
        grant(&mut caps, Path::new("/dev/null"), true, ReadWrite, false)?;
        grant(&mut caps, scratch, false, ReadWrite, true)?;
        if let Some(state) = self.state {
            let exe = std::env::current_exe().map_err(|_| Error::Path)?;
            grant(&mut caps, &exe, true, Read, true)?;
            grant(&mut caps, &state, false, ReadWrite, true)?;
        }
        let cwd = std::env::current_dir().map_err(|_| Error::Path)?;
        let mode = match self.workdir {
            DirectoryAccess::None => None,
            DirectoryAccess::Read => Some(Read),
            DirectoryAccess::Write => Some(Write),
            DirectoryAccess::ReadWrite => Some(ReadWrite),
        };
        if let Some(mode) = mode {
            grant(&mut caps, &cwd, false, mode, true)?;
        }
        let fs = self.filesystem;
        for (paths, file, mode) in [
            (fs.allow, false, ReadWrite),
            (fs.read, false, Read),
            (fs.write, false, Write),
            (fs.allow_file, true, ReadWrite),
            (fs.read_file, true, Read),
            (fs.write_file, true, Write),
        ] {
            for path in paths {
                grant(&mut caps, &path, file, mode, false)?;
            }
        }
        for item in self.grants {
            let (file, mode) = match item.kind {
                Kind::ReadDirectory => (false, Read),
                Kind::WriteDirectory => (false, ReadWrite),
                Kind::ReadFile => (true, Read),
                Kind::WriteFile => (true, ReadWrite),
                _ => return Err(Error::Path),
            };
            grant(&mut caps, Path::new(&item.resource), file, mode, true)?;
        }
        caps.deduplicate();
        for cap in caps.fs_capabilities() {
            if self
                .protected
                .iter()
                .any(|p| cap.resolved.starts_with(p) || p.starts_with(&cap.resolved))
            {
                return Err(Error::Path);
            }
        }
        if let Some(port) = self.proxy_port {
            caps = caps.proxy_only(port);
        } else if self.block
            || !self.local.is_empty()
            || !self.connect.is_empty()
            || !self.listen.is_empty()
        {
            caps = caps.block_network();
        }
        for port in self.connect {
            caps.add_tcp_connect_port(port);
        }
        for port in self.listen {
            caps.add_tcp_bind_port(port);
        }
        for port in self.local {
            caps.add_localhost_port(port);
        }
        Ok(caps)
    }
}

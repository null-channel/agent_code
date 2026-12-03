//! Finding the program to start, for a given working directory, without
//! ever looking in the server's own working directory.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Component, Path, PathBuf};

/// The program to start with `cwd` as its working directory.
///
/// - An absolute path is used as is.
/// - A relative path (`./bin/agent`, `bin/agent`) is joined to `cwd`, so
///   it names the same file whatever directory the server runs in.
/// - A bare name (`agent`) is looked up on `path` (the `PATH` the program
///   will get), in its absolute entries only: an empty or relative entry
///   names a directory relative to wherever the lookup happens.
///
/// Errors: `NotFound` when a bare name is on no absolute `PATH` entry;
/// `InvalidInput` when `cwd` is not absolute, since a relative one names a
/// directory relative to the server's own working directory.
pub(crate) fn resolve(program: &str, cwd: &Path, path: Option<&OsStr>) -> io::Result<PathBuf> {
    if !cwd.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the working directory `{}` is not an absolute path",
                cwd.display()
            ),
        ));
    }
    let p = Path::new(program);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    if !is_bare(program) {
        return Ok(cwd.join(p));
    }
    path.into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(p))
        .find(|candidate| runnable(candidate))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found on PATH"))
}

/// True for a bare program name (`agent`), looked up on `PATH`; false for
/// a path, absolute or relative (`/bin/agent`, `./agent`, `bin/agent`).
pub(crate) fn is_bare(program: &str) -> bool {
    let mut parts = Path::new(program).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// The `PATH` a program gets:`PATH` from `env` when it sets one, else the
/// server's.
pub(crate) fn path_for<'a>(
    mut env: impl Iterator<Item = (&'a String, &'a String)>,
) -> Option<OsString> {
    env.find(|(k, _)| *k == "PATH")
        .map(|(_, v)| OsString::from(v))
        .or_else(|| std::env::var_os("PATH"))
}

fn runnable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_and_relative_paths() {
        let cwd = Path::new("/project");
        assert_eq!(
            resolve("/usr/bin/agent", cwd, None).unwrap(),
            PathBuf::from("/usr/bin/agent")
        );
        assert_eq!(
            resolve("./bin/agent", cwd, None).unwrap(),
            PathBuf::from("/project/./bin/agent")
        );
        assert_eq!(
            resolve("bin/agent", cwd, None).unwrap(),
            PathBuf::from("/project/bin/agent")
        );
    }

    #[test]
    fn a_relative_directory_is_refused() {
        // It would name a directory in the server's own working directory.
        for program in ["./bin/agent", "bin/agent", "agent", "/usr/bin/agent"] {
            let e = resolve(program, Path::new("project"), None).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{program}");
        }
    }

    #[test]
    fn bare_names_search_only_absolute_path_entries() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let exe = bin.join("agentcode-test-agent");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths(["", "bin", ".", bin.to_str().unwrap()]).unwrap();
        assert_eq!(
            resolve("agentcode-test-agent", dir.path(), Some(&path)).unwrap(),
            exe
        );
        // Only relative entries: never found, even though `cwd/bin` has it.
        let path = std::env::join_paths(["", "bin", "."]).unwrap();
        let e = resolve("agentcode-test-agent", dir.path(), Some(&path)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert_eq!(
            resolve("agentcode-test-agent", dir.path(), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }
}

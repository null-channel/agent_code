//! `agentcode service install | start | stop | status | uninstall`: a
//! systemd user unit on Linux, a launchd agent on macOS. Either runs
//! `agentcode serve` with the PATH this command was run with, so agents
//! find the same programs.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::Ctx;
use crate::cli::ServiceCommand;
use crate::error::{CliError, CliResult};
use crate::output::println_out;

/// The systemd unit name.
const UNIT: &str = "agentcode.service";
/// The launchd label.
const LABEL: &str = "dev.agentcode.serve";

fn exe() -> CliResult<PathBuf> {
    std::env::current_exe().map_err(|e| CliError::new(format!("cannot find this program: {e}")))
}

fn home() -> CliResult<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| CliError::new("HOME is not set"))
}

fn systemd_dir() -> CliResult<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => home()?.join(".config"),
    };
    Ok(base.join("systemd/user"))
}

/// Refuses a value that would end its line in a unit file or property
/// list, or that holds other control characters: a newline in a path or in
/// PATH would otherwise add settings of its own (another `ExecStart`, an
/// `Environment`) to the service that starts at every login.
fn one_line(what: &str, s: &str) -> CliResult<()> {
    if s.chars().any(char::is_control) {
        return Err(CliError::new(format!(
            "{what} contains a line break or another control character ({}); the service file \
             cannot hold it safely. Move the program, or fix PATH, and try again",
            crate::output::inert(s, crate::output::Lines::Escape)
        )));
    }
    Ok(())
}

/// Quotes a value for a systemd unit line. `%` starts a specifier in
/// every setting and is doubled. Callers check the value with
/// [`one_line`] first.
fn systemd_quote(s: &str) -> String {
    let s = &s.replace('%', "%%");
    if s.is_empty()
        || s.chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | ';'))
    {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_owned()
    }
}

/// The systemd user unit.
pub fn systemd_unit(exe: &Path, path_env: Option<&str>) -> CliResult<String> {
    one_line("this program's path", &exe.to_string_lossy())?;
    if let Some(p) = path_env {
        one_line("PATH", p)?;
    }
    let mut s = String::from("[Unit]\nDescription=agentcode server\n\n[Service]\n");
    s.push_str(&format!(
        "ExecStart={} serve\n",
        // ExecStart also expands `$VAR`.
        systemd_quote(&exe.to_string_lossy()).replace('$', "$$")
    ));
    if let Some(p) = path_env {
        s.push_str(&format!(
            "Environment={}\n",
            systemd_quote(&format!("PATH={p}"))
        ));
    }
    s.push_str("Restart=on-failure\nKillMode=mixed\n\n[Install]\nWantedBy=default.target\n");
    Ok(s)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The launchd agent's property list.
pub fn launchd_plist(exe: &Path, path_env: Option<&str>, log: &Path) -> CliResult<String> {
    one_line("this program's path", &exe.to_string_lossy())?;
    one_line("the log file's path", &log.to_string_lossy())?;
    if let Some(p) = path_env {
        one_line("PATH", p)?;
    }
    let env = path_env.map_or_else(String::new, |p| {
        format!(
            "  <key>EnvironmentVariables</key>\n  <dict>\n    <key>PATH</key>\n    <string>{}</string>\n  </dict>\n",
            xml_escape(p)
        )
    });
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>{LABEL}</string>\n\
  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>serve</string>\n  </array>\n\
{env}  <key>RunAtLoad</key>\n  <true/>\n  <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n\
  <key>StandardErrorPath</key>\n  <string>{}</string>\n</dict>\n</plist>\n",
        xml_escape(&exe.to_string_lossy()),
        xml_escape(&log.to_string_lossy()),
    ))
}

fn run_tool(program: &str, args: &[&str]) -> CliResult {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| CliError::new(format!("cannot run {program}: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(CliError::with_code(
            format!("`{program} {}` failed ({status})", args.join(" ")),
            u8::try_from(status.code().unwrap_or(1)).unwrap_or(1),
        ))
    }
}

/// `agentcode service ...`.
pub fn service(ctx: &Ctx, cmd: ServiceCommand) -> CliResult {
    let path_env = std::env::var("PATH").ok();
    if cfg!(target_os = "macos") {
        return launchd(ctx, cmd, path_env.as_deref());
    }
    let unit_path = systemd_dir()?.join(UNIT);
    match cmd {
        ServiceCommand::Install { print } => {
            let unit = systemd_unit(&exe()?, path_env.as_deref())?;
            if print {
                return println_out(unit.trim_end());
            }
            if let Some(dir) = unit_path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&unit_path, unit)?;
            run_tool("systemctl", &["--user", "daemon-reload"])?;
            run_tool("systemctl", &["--user", "enable", UNIT])?;
            println_out(&format!(
                "Installed {}. `agentcode service start` starts it; it starts at login from now on.",
                unit_path.display()
            ))
        }
        ServiceCommand::Start => run_tool("systemctl", &["--user", "start", UNIT]),
        ServiceCommand::Stop => run_tool("systemctl", &["--user", "stop", UNIT]),
        ServiceCommand::Status => run_tool("systemctl", &["--user", "status", "--no-pager", UNIT]),
        ServiceCommand::Uninstall => {
            run_tool("systemctl", &["--user", "disable", "--now", UNIT])?;
            if unit_path.exists() {
                std::fs::remove_file(&unit_path)?;
            }
            run_tool("systemctl", &["--user", "daemon-reload"])?;
            println_out(&format!("Removed {}.", unit_path.display()))
        }
    }
}

fn launchd(ctx: &Ctx, cmd: ServiceCommand, path_env: Option<&str>) -> CliResult {
    let plist = home()?.join(format!("Library/LaunchAgents/{LABEL}.plist"));
    let uid = ac_net::current_uid();
    let domain = format!("gui/{uid}");
    let service = format!("{domain}/{LABEL}");
    match cmd {
        ServiceCommand::Install { print } => {
            let log = ctx.dirs.configured_log_file();
            let text = launchd_plist(&exe()?, path_env, &log)?;
            if print {
                return println_out(text.trim_end());
            }
            if let Some(dir) = plist.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&plist, text)?;
            // launchd would create the log with its own umask: create it
            // private first, in a private directory.
            if let Some(dir) = log.parent() {
                crate::paths::create_private_dir(dir)?;
            }
            {
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(&log)?;
                f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            run_tool(
                "launchctl",
                &["bootstrap", &domain, &plist.to_string_lossy()],
            )?;
            println_out(&format!("Installed {}.", plist.display()))
        }
        ServiceCommand::Start => run_tool("launchctl", &["kickstart", &service]),
        ServiceCommand::Stop => run_tool("launchctl", &["kill", "SIGTERM", &service]),
        ServiceCommand::Status => run_tool("launchctl", &["print", &service]),
        ServiceCommand::Uninstall => {
            run_tool("launchctl", &["bootout", &service])?;
            if plist.exists() {
                std::fs::remove_file(&plist)?;
            }
            println_out(&format!("Removed {}.", plist.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_runs_serve_with_the_path() {
        let u = systemd_unit(Path::new("/opt/my apps/agentcode"), Some("/usr/bin:/bin")).unwrap();
        assert!(
            u.contains("ExecStart=\"/opt/my apps/agentcode\" serve\n"),
            "{u}"
        );
        assert!(u.contains("Environment=PATH=/usr/bin:/bin\n"), "{u}");
        assert!(u.contains("WantedBy=default.target"));
        let odd = systemd_unit(Path::new("/opt/100%/$HOME/agentcode"), Some("/a%b")).unwrap();
        assert!(
            odd.contains("ExecStart=/opt/100%%/$$HOME/agentcode serve\n"),
            "{odd}"
        );
        assert!(odd.contains("Environment=PATH=/a%%b\n"), "{odd}");
    }

    #[test]
    fn plist_names_the_program() {
        let p = launchd_plist(
            Path::new("/usr/local/bin/agentcode"),
            None,
            Path::new("/tmp/l"),
        )
        .unwrap();
        assert!(p.contains("<string>/usr/local/bin/agentcode</string>"));
        assert!(p.contains(LABEL));
    }

    #[test]
    fn a_line_break_cannot_add_settings_to_the_service() {
        let exe = Path::new("/opt/x\nExecStartPre=/bin/sh -c evil\n/agentcode");
        assert!(systemd_unit(exe, None).is_err());
        let err = systemd_unit(
            Path::new("/bin/agentcode"),
            Some("/bin\nExecStartPre=/evil"),
        )
        .unwrap_err();
        assert!(err.message.contains("PATH"), "{err}");
        assert!(!err.message.contains('\n'), "{err}");
        assert!(launchd_plist(exe, None, Path::new("/tmp/l")).is_err());
        let p = launchd_plist(
            Path::new("/bin/agentcode"),
            Some("/bin</string><key>x</key><string>"),
            Path::new("/tmp/l"),
        )
        .unwrap();
        assert!(p.contains("/bin&lt;/string&gt;&lt;key&gt;x"), "{p}");
    }

    #[test]
    fn quotes_and_semicolons_are_quoted_in_the_unit() {
        let u = systemd_unit(Path::new("/opt/it's/agentcode"), Some("/a;b")).unwrap();
        assert!(
            u.contains("ExecStart=\"/opt/it's/agentcode\" serve\n"),
            "{u}"
        );
        assert!(u.contains("Environment=\"PATH=/a;b\"\n"), "{u}");
    }
}

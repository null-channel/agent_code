//! `ac-driver-ext`: the host for out-of-process drivers.
//!
//! Owner: C6 (see `docs/build-plan.md` and `AGENTS.md`). Governed by
//! `docs/agents.md` sections 2, 3, 5.2 and 6.
//!
//! [`ExtDriver`] implements [`ac_driver_api::Driver`] by running a separate
//! program that speaks the stdio driver protocol
//! ([`ac_protocol::driver::methods`]) and proxying every call to it:
//!
//! - The program is named by the agent's settings: `command` (an array:
//!   program then arguments) and optional `env` (an object of strings added
//!   to the server's environment). [`ExtDriverOptions::default_command`]
//!   covers agents whose settings name none, for a bundled bridge. The
//!   settings are also passed to the driver unchanged in `session/open` and
//!   `driver/probe`.
//! - The program is resolved for the session's directory, or the directory
//!   a probe is given ([`LaunchSpec::for_dir`]): a relative path is joined
//!   to it and the process starts there; a bare name is looked up on the
//!   absolute `PATH` entries. Never against the server's own directory,
//!   except a relative path in a probe given no directory (as before). A
//!   probe resolves a bare name as a session does, so it reuses the
//!   session's process.
//! - A probe reports a program that could not be found or started as not
//!   installed, and one that started and then failed as failing (installed,
//!   with the reason).
//! - One process serves every session with the same command and
//!   environment. The host chooses each driver-side session id, sends it in
//!   `session/open`, and routes `driver/event` notifications by it. Events
//!   for unknown sessions are logged and dropped.
//! - A new process gets `driver/initialize` first; a driver speaking a
//!   protocol version this host does not is refused. `driver/shutdown` stops
//!   a process cleanly (when idle, on [`ExtDriver::shutdown`], after a
//!   probe), followed by a kill after the grace period.
//! - If `session/open` succeeds and the driver sent no `ready`, the host
//!   sends one built from the open result. Events the driver sends while
//!   opening are held until then, and dropped if the open fails.
//! - Each method returns only after the events the driver wrote before its
//!   answer are on the session's channel, so `turn_started` precedes the
//!   return of `start_turn` and nothing follows the return of `close`.
//! - The process is the leader of a process group of its own. Whenever it
//!   stops (it exits, is shut down, is given up on, or its last handle is
//!   dropped), the whole group is stopped: `SIGTERM`, then `SIGKILL` after a
//!   grace period, so nothing it started is left behind.
//! - A process that exits (noticed from its exit, even while something it
//!   started still holds its output), stops answering (any call past its
//!   timeout), writes a malformed or oversized line, or closes its output
//!   is dead:
//!   every live session gets exactly one `fatal` (code `crashed`), pending
//!   and later calls return `crashed`, and the next `open` starts a fresh
//!   process. Restarting sessions on it is the server's job (resume tokens).
//! - A `driver/event` of a type this host does not know is skipped (logged
//!   at debug level); it is not a protocol error.
//! - The driver's stderr is logged line by line under the
//!   `ac_driver_ext::stderr` target and never interpreted. Environment
//!   values are never logged.
//! - Optional methods (`steer`, `fork`, `rewind`) and image input are
//!   refused as `unsupported` without a round trip when the session's
//!   capabilities do not declare them.

#![warn(missing_docs)]

mod driver;
mod group;
mod lines;
mod options;
mod process;
mod program;
mod route;
mod rpc;
mod session;

pub use driver::ExtDriver;
pub use options::{EXT_KIND, ExtDriverOptions, LaunchSpec, SETTINGS_COMMAND, SETTINGS_ENV};
pub use session::ExtSession;

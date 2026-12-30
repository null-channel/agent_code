//! The command line, as `clap` types. Every command is described here;
//! `main.rs` dispatches them.

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

mod git;

pub use git::{MachinesArgs, MachinesCommand, PrArgs, ProjectsCreateArgs, PushArgs};

/// agentcode: a coding-agent server that runs where your code lives.
#[derive(Debug, Parser)]
#[command(name = "agentcode", version, propagate_version = true)]
pub struct Cli {
    /// Options every command shares.
    #[command(flatten)]
    pub global: Global,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// Options shared by every command.
#[derive(Debug, Clone, Args)]
pub struct Global {
    /// Print JSON instead of tables and sentences.
    #[arg(long, global = true)]
    pub json: bool,
    /// The local server's Unix socket (default:
    /// `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`, or `$AGENTCODE_SOCKET`).
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    /// Use the server named NAME in `servers.toml`.
    #[arg(long, global = true, value_name = "NAME", conflicts_with_all = ["url", "ssh"])]
    pub server: Option<String>,
    /// Reach a server by WebSocket (`ws://` or `wss://`).
    #[arg(long, global = true, value_name = "URL", conflicts_with = "ssh")]
    pub url: Option<String>,
    /// Reach a server through `ssh HOST agentcode connect --stdio`.
    #[arg(long, global = true, value_name = "HOST")]
    pub ssh: Option<String>,
    /// A file holding the token for `--url` (default: `$AGENTCODE_TOKEN`).
    #[arg(long, global = true, value_name = "FILE")]
    pub token_file: Option<PathBuf>,
    /// Do not start a local server when none is running.
    #[arg(long, global = true)]
    pub no_start: bool,
}

/// The commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Private stdio endpoint used by the daemon.
    #[command(hide = true)]
    NativeWorker,
    /// Private launch process. The application never runs in the daemon.
    #[command(hide = true)]
    SandboxWorker {
        #[arg(last = true, required = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Single-threaded process that applies the kernel sandbox before exec.
    #[command(hide = true)]
    SandboxExec {
        #[arg(last = true, required = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Run the server.
    Serve(ServeArgs),
    /// Stop the local server. Sessions are kept; a turn that is running is
    /// interrupted. The next command, editor or app that needs a server
    /// starts one.
    Stop(StopArgs),
    /// The bridge an editor runs: JSON-RPC on stdin and stdout, a server on
    /// the other side.
    Connect(ConnectArgs),
    /// Run one turn without a user interface.
    Run(RunArgs),
    /// List sessions.
    Sessions(SessionsArgs),
    /// List agents.
    Agents(AgentsArgs),
    /// List projects; create one from a name or a repository; archive or
    /// unarchive one; trust, untrust or preview a project's own
    /// configuration (`.agentcode/`).
    Projects(ProjectsArgs),
    /// The other computers this server reaches over SSH: list them, add,
    /// remove, or try one again now.
    Machines(MachinesArgs),
    /// Commit what a session changed and push its branch to the project's
    /// remote (`origin`).
    Push(PushArgs),
    /// Push a session's work, then open a pull request for its branch on
    /// GitHub (with the `gh` program), or show the one already open.
    Pr(PrArgs),
    /// Usage tables and export.
    Usage(UsageArgs),
    /// Telemetry: status, enable, disable, preview, log, reset-id.
    #[command(subcommand)]
    Telemetry(TelemetryCommand),
    /// Create, list and revoke access tokens.
    #[command(subcommand)]
    Token(TokenCommand),
    /// Print a one-time pairing code a client exchanges for a token.
    Pair(PairArgs),
    /// The model catalog.
    #[command(subcommand)]
    Models(ModelsCommand),
    /// Check agents, Node for the Claude driver, git, paths and the server.
    Doctor,
    /// One-time setup: asks once whether to turn telemetry on.
    Setup(SetupArgs),
    /// Manage the systemd user unit (launchd agent on macOS).
    #[command(subcommand)]
    Service(ServiceCommand),
}

/// `serve`.
#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Also listen for WebSocket connections on this address, for example
    /// `127.0.0.1:7433`.
    #[arg(long, value_name = "ADDR")]
    pub listen: Option<SocketAddr>,
    /// TLS certificate (PEM) for the WebSocket listener.
    #[arg(long, value_name = "FILE", requires = "tls_key")]
    pub tls_cert: Option<PathBuf>,
    /// TLS private key (PEM) for the WebSocket listener.
    #[arg(long, value_name = "FILE", requires = "tls_cert")]
    pub tls_key: Option<PathBuf>,
    /// Allow plaintext WebSocket on an address other than loopback (for a
    /// VPN such as Tailscale or WireGuard).
    #[arg(long)]
    pub allow_plaintext: bool,
    /// An extra allowed `Origin` for browser clients (repeatable).
    #[arg(long, value_name = "ORIGIN")]
    pub allow_origin: Vec<String>,
    /// Serve the web UI from this directory on the WebSocket listener.
    #[arg(long, value_name = "DIR")]
    pub web: Option<PathBuf>,
    /// Register the scripted mock driver (for tests and demos). Also
    /// `AGENTCODE_MOCK_DRIVER=1`.
    #[arg(long)]
    pub mock: bool,
    /// Do not check every agent when the server starts.
    #[arg(long)]
    pub no_probe: bool,
    /// Started in the background by a bridge: leave the terminal's session.
    #[arg(long, hide = true)]
    pub detached: bool,
}

/// `stop`.
#[derive(Debug, Clone, Args)]
pub struct StopArgs {
    /// Only when the server was built before this program (or does not say
    /// when it was built): what a newly installed program runs to replace
    /// the server an older one left running.
    #[arg(long)]
    pub if_older: bool,
    /// Only when no turn is running and no request is waiting for an
    /// answer.
    #[arg(long)]
    pub if_idle: bool,
}

/// `connect`.
#[derive(Debug, Clone, Args)]
pub struct ConnectArgs {
    /// Speak line-delimited JSON-RPC on stdin and stdout.
    #[arg(long, required = true)]
    pub stdio: bool,
}

/// What `run` does when the agent asks for permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PermissionPolicy {
    /// Allow once.
    Allow,
    /// Deny.
    Deny,
}

/// What `run` does when the agent asks a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum QuestionPolicy {
    /// Decline to answer.
    Decline,
    /// Pick the first option of every question.
    First,
}

/// `run`.
#[derive(Debug, Clone, Args)]
pub struct RunArgs {
    /// The prompt.
    #[arg(required = true, num_args = 1..)]
    pub prompt: Vec<String>,
    /// The agent to use (default: the first available one).
    #[arg(long, value_name = "ID")]
    pub agent: Option<String>,
    /// The model to use.
    #[arg(long, value_name = "MODEL")]
    pub model: Option<String>,
    /// The project directory (default: the current directory).
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,
    /// Answer permission requests this way.
    #[arg(long, value_enum, value_name = "POLICY")]
    pub permission: Option<PermissionPolicy>,
    /// Answer questions this way.
    #[arg(long, value_enum, value_name = "POLICY")]
    pub question: Option<QuestionPolicy>,
    /// Run the session on this computer (a name or id from `agentcode
    /// machines`), in its checkout of the project's repository; one is
    /// cloned there first when it has none.
    #[arg(long, value_name = "COMPUTER")]
    pub on: Option<String>,
    /// Commit and push the session's work after every turn.
    #[arg(long)]
    pub auto_push: bool,
}

/// `sessions`.
#[derive(Debug, Clone, Args)]
pub struct SessionsArgs {
    /// Include archived sessions.
    #[arg(long)]
    pub all: bool,
    /// Only this project's sessions.
    #[arg(long, value_name = "ID")]
    pub project: Option<String>,
    /// At most this many.
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
}

/// `agents`.
#[derive(Debug, Clone, Args)]
pub struct AgentsArgs {
    /// Check every agent now (install and sign-in state).
    #[arg(long)]
    pub probe: bool,
    /// List agents available under this project's nono policy, including
    /// its own definitions when trusted. Give a directory or project id.
    #[arg(long, value_name = "DIR|ID")]
    pub project: Option<String>,
}

/// `projects`.
#[derive(Debug, Clone, Args)]
pub struct ProjectsArgs {
    /// Include archived projects in the list.
    #[arg(long)]
    pub all: bool,
    /// What to do (default: list the projects, in the server's order).
    #[command(subcommand)]
    pub command: Option<ProjectsCommand>,
}

/// `projects ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum ProjectsCommand {
    /// Make a project: a new directory from a name (a git repository by
    /// default), or a clone of a repository from its address. This can
    /// take minutes for a large repository.
    Create(ProjectsCreateArgs),
    /// Show what the project's own configuration (`.agentcode/`) defines,
    /// ask, then trust the project so the server loads it.
    Trust {
        /// A directory in the project (default: the current directory). It
        /// is added as a project when no project holds it.
        path: Option<PathBuf>,
        /// Trust without asking (needed when standard input is not a
        /// terminal).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Stop loading the project's own configuration.
    Untrust {
        /// A directory in the project (default: the current directory).
        path: Option<PathBuf>,
    },
    /// Show what trusting the project loads, changing nothing.
    Config {
        /// A directory in the project (default: the current directory).
        path: Option<PathBuf>,
    },
    /// Archive the project: it leaves the lists with its sessions; nothing
    /// is deleted. Adding it again or starting a session in it brings it
    /// back.
    Archive {
        /// A directory in the project (default: the current directory).
        path: Option<PathBuf>,
    },
    /// Bring an archived project back into the lists.
    Unarchive {
        /// A directory in the project (default: the current directory).
        path: Option<PathBuf>,
    },
}

/// How usage is grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GroupBy {
    /// By day.
    Day,
    /// By agent.
    Agent,
    /// By model.
    Model,
    /// By project.
    Project,
    /// By session.
    Session,
}

/// Export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormatArg {
    /// Comma-separated values.
    Csv,
    /// A JSON array.
    Json,
}

/// The period usage covers.
#[derive(Debug, Clone, Args)]
pub struct Period {
    /// From this long ago (`7d`, `24h`, `30m`, `2w`) or this date or time
    /// (`2026-11-01`, RFC 3339).
    #[arg(long, value_name = "WHEN")]
    pub since: Option<String>,
    /// Up to this long ago or this date or time.
    #[arg(long, value_name = "WHEN")]
    pub until: Option<String>,
}

/// `usage`.
#[derive(Debug, Clone, Args)]
pub struct UsageArgs {
    /// The period.
    #[command(flatten)]
    pub period: Period,
    /// How to group the rows.
    #[arg(long, value_enum, default_value = "day")]
    pub by: GroupBy,
    /// Export instead of summarising.
    #[command(subcommand)]
    pub command: Option<UsageCommand>,
}

/// `usage export`.
#[derive(Debug, Clone, Subcommand)]
pub enum UsageCommand {
    /// Write the per-turn rows as CSV or JSON.
    Export {
        /// The format.
        #[arg(long, value_enum, default_value = "csv")]
        format: ExportFormatArg,
        /// Write to this file instead of standard output.
        #[arg(long, short, value_name = "FILE")]
        output: Option<PathBuf>,
    },
}

/// `telemetry ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum TelemetryCommand {
    /// On or off, why, endpoint, time of the last report.
    Status,
    /// Turn telemetry on.
    Enable,
    /// Turn telemetry off.
    Disable,
    /// Exactly the JSON the next report would contain.
    Preview,
    /// Every report this server has sent.
    Log,
    /// Replace the random install id.
    ResetId,
}

/// `token ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum TokenCommand {
    /// Create a token. Its secret is printed once.
    Create {
        /// A name to recognise it by.
        name: String,
        /// A scope: read, operate or admin (repeatable; default read and
        /// operate).
        #[arg(long = "scope", value_name = "SCOPE")]
        scopes: Vec<String>,
        /// Expire after this long (`30d`, `12h`).
        #[arg(long, value_name = "DURATION")]
        expires_in: Option<String>,
        /// Also write the secret to this file (mode 0600) instead of
        /// printing it.
        #[arg(long, value_name = "FILE")]
        save: Option<PathBuf>,
    },
    /// List tokens.
    List,
    /// Revoke a token.
    Revoke {
        /// The token id.
        id: String,
    },
}

/// `pair`.
#[derive(Debug, Clone, Args)]
pub struct PairArgs {
    /// A scope the redeemed token gets (repeatable).
    #[arg(long = "scope", value_name = "SCOPE")]
    pub scopes: Vec<String>,
    /// A name for the redeemed token.
    #[arg(long)]
    pub name: Option<String>,
    /// How long the code is valid, in seconds.
    #[arg(long, value_name = "SECS")]
    pub ttl: Option<u32>,
}

/// `models ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum ModelsCommand {
    /// Download a model catalog from URL and use it from the next server
    /// start.
    Refresh {
        /// Where to download the catalog from.
        url: String,
    },
}

/// `setup`.
#[derive(Debug, Clone, Args)]
pub struct SetupArgs {
    /// Answer the telemetry question without asking.
    #[arg(long, value_enum, value_name = "ANSWER")]
    pub telemetry: Option<YesNo>,
}

/// A yes or no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum YesNo {
    /// Yes.
    Yes,
    /// No.
    No,
}

/// `service ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum ServiceCommand {
    /// Write and enable the unit (agent on macOS).
    Install {
        /// Print the unit instead of installing it.
        #[arg(long)]
        print: bool,
    },
    /// Start the service.
    Start,
    /// Stop the service.
    Stop,
    /// Show the service's state.
    Status,
    /// Disable and remove the unit.
    Uninstall,
}

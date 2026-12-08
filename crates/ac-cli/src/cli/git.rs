//! The command line for other computers, projects made from a name or a
//! repository, and pushing a session's work (docs/machines-and-git.md,
//! section 7). What a person reads says "computer"; the command is
//! `machines`.

use clap::{ArgGroup, Args, Subcommand};

/// `machines`.
#[derive(Debug, Clone, Args)]
pub struct MachinesArgs {
    /// What to do (default: list the computers).
    #[command(subcommand)]
    pub command: Option<MachinesCommand>,
}

/// `machines ...`.
#[derive(Debug, Clone, Subcommand)]
pub enum MachinesCommand {
    /// Add a computer the server reaches over SSH (`ssh HOST agentcode
    /// connect --stdio`). Its projects and sessions are then listed with
    /// this computer's. Needs SSH to work without a question: a key, and
    /// the host already known.
    Add {
        /// The host as `ssh` takes it: a name from `~/.ssh/config`, a host
        /// name or `user@host`.
        host: String,
        /// The name to show for it (default: the host).
        #[arg(long)]
        name: Option<String>,
        /// The `agentcode` program on that computer, when it is not on its
        /// `PATH` (for example `~/.cargo/bin/agentcode`).
        #[arg(long, value_name = "PATH")]
        command: Option<String>,
    },
    /// Stop reaching a computer. Its projects and sessions leave the lists;
    /// nothing on that computer changes.
    Remove {
        /// The computer: its name or its id.
        computer: String,
    },
    /// Try to reach a computer that is not connected again now, instead of
    /// waiting for the server's next attempt.
    Connect {
        /// The computer: its name or its id.
        computer: String,
    },
}

/// `projects create`.
#[derive(Debug, Clone, Args)]
#[command(group(ArgGroup::new("repository").args(["github", "local", "none"])))]
pub struct ProjectsCreateArgs {
    /// A name for a new project, or the address of a repository to clone:
    /// anything `git clone` takes as a URL (`https://host/path`,
    /// `git@host:path`, `host:path`). A repository that is already a
    /// project there is not cloned again.
    pub what: String,
    /// Back the new project with a new GitHub repository (private unless
    /// --public), made with the `gh` program on that computer.
    #[arg(long)]
    pub github: bool,
    /// Make the new project a git repository with no remote (the default).
    #[arg(long)]
    pub local: bool,
    /// Make the new project a plain directory, without git.
    #[arg(long)]
    pub none: bool,
    /// With --github: make the repository public.
    #[arg(long, requires = "github")]
    pub public: bool,
    /// Make it in this directory: absolute, or beginning with `~/`
    /// (default: the projects directory of that computer, `~/code`).
    #[arg(long, value_name = "DIR")]
    pub dir: Option<String>,
    /// Make it on this computer (a name or id from `agentcode machines`;
    /// default: the server's own).
    #[arg(long, value_name = "COMPUTER")]
    pub on: Option<String>,
}

/// `push`.
#[derive(Debug, Clone, Args)]
pub struct PushArgs {
    /// The session whose work is pushed.
    pub session: String,
    /// The commit message, when there is something to commit (default: the
    /// session's title).
    #[arg(long, short, value_name = "TEXT")]
    pub message: Option<String>,
}

/// `pr`.
#[derive(Debug, Clone, Args)]
pub struct PrArgs {
    /// The session whose branch the pull request is for.
    pub session: String,
    /// The pull request's title, and the commit message when there is
    /// something to commit (default: the session's title).
    #[arg(long, value_name = "TEXT")]
    pub title: Option<String>,
    /// The pull request's description.
    #[arg(long, value_name = "TEXT")]
    pub body: Option<String>,
    /// Open it as a draft.
    #[arg(long)]
    pub draft: bool,
}

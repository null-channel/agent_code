# 12. Other computers and git

One agentcode server can show the work on your other computers beside its
own, and a project can be a git repository rather than a directory on one
computer. Together they mean you add a repository once and then choose,
when you start a session, which computer it runs on. If that computer has no
copy of the repository yet, it is cloned there first.

Nothing here is required. A project can still be a plain directory, and a
server with no other computers works as before.

## Other computers

A *computer* here is another machine that has agentcode installed and that
this one can reach with `ssh`. Your server keeps a connection to each and
lists its projects and sessions with its own. You do not switch between
them: there is one list.

Add one in the app under **Settings > Computers** (the SSH host is all it
needs), or from a terminal:

```sh
agentcode machines add devbox
agentcode machines                 # the computers and whether each is connected
agentcode machines connect devbox  # try again now, when one is not connected
agentcode machines remove devbox
```

The host is anything `ssh` takes: a name from `~/.ssh/config`, a host name,
or `user@host`. `--name` gives it another name to show. Removing a computer
changes nothing on it; its projects and sessions leave your lists.

What has to be true of the other computer:

- **SSH works without a question.** Your server runs
  `ssh -T -o BatchMode=yes -- <host> agentcode connect --stdio`, so a
  password prompt or an unknown host key is a failure, shown as what `ssh`
  said. Use a key, and connect once by hand so the host is known.
- **`agentcode` is installed there**, and on the `PATH` of a non-interactive
  SSH command, which often differs from your login shell's. If it is not,
  give its path: "Program on that computer" behind **More** in the app, or
  `agentcode machines add devbox --command ~/.cargo/bin/agentcode`.
- Its server does not need to be running: the connection starts it.

When a computer cannot be reached, its sessions stay in the list, dimmed,
and opening one says "devbox is not connected." Your server keeps trying
(at once, then after 1 second, doubling to a minute), and everything comes
back by itself when the computer does. What it remembers of a computer that
is away lasts until your own server restarts.

Each computer keeps its own sessions, agents, configuration, credentials and
project trust. Trusting a project on one computer says nothing about its
checkout on another.

## Projects from a name or a repository

The app's **Add project** has one field. What you type decides what happens:

| You type | What happens |
|----------|--------------|
| a name, such as `notes` | a new directory `~/code/notes` with a git repository in it |
| a repository, such as `git@github.com:you/app.git` or `https://…` | it is cloned to `~/code/app` |
| a path, such as `~/work/app` | that existing directory is added, as before |

Under the field, on a computer that has the `gh` program, is **Create
GitHub repository**. Checked, the new project gets a private repository on
your GitHub account as its `origin`. Unchecked, it is a git repository on
that computer only, with no remote. The box starts unchecked and stays as
you last left it. agentcode runs `gh repo create` and never reads `gh`'s
token, so `gh auth login` must have been done there.

Behind **Options** are whether that repository is private or public (or,
without it, whether the directory gets git at all), the directory the
project goes in, and the computer.

From a terminal:

```sh
agentcode projects create notes                       # git, no remote
agentcode projects create app --github                # and a private GitHub repository
agentcode projects create app --github --public
agentcode projects create scratch --none --dir ~/tmp  # a plain directory
agentcode projects create git@github.com:you/app.git  # clone
agentcode projects create git@github.com:you/app.git --on devbox
```

Cloning a repository that is already a project on that computer clones
nothing: you get that project. A directory that exists and is something else is
refused. If `git` or `gh` fails, what it printed is shown and nothing is
left behind.

Git runs as you, with your own configuration, SSH keys and credential
helpers on that computer, and it never asks a question: a repository that
needs a password typed fails with git's message.

## One project, wherever its copies are

Projects whose `origin` is the same repository are one project in the app:
one bar in the sidebar, with the sessions of every copy under it, newest
first.

Once you have added a computer, the app says where things are:

- A session on another computer names it under its title: "Codex on
  devbox". A session on this computer names none.
- An open session ends the line under its tabs with its computer: "Codex ·
  gpt-5 · on devbox".
- A project's page lists, under the project's name, each computer that has
  a copy and the directory it is in.

Nothing about a project or a session appears in the app until its computer
has been added: installing agentcode on a computer does not add it.

Where a session is started (a project's page, the new-session dialog) there
is **Run on** beside the agent and model, listing this computer and the
connected ones. It starts at the computer the project's last session ran
on. A computer without a copy says "(will clone)": choosing it clones the
repository there, then starts the session. The agents offered are that
computer's. With no other computers, Run on is not shown.

```sh
agentcode run --on devbox "fix the failing tests"
```

run from a checkout here starts the session in the same repository on
`devbox`, cloning it there first if needed. A project with no remote runs
only where its directory is.

Before a session starts, the server fetches `origin` and, when the checkout
has no changes of its own and is only behind, fast-forwards it, so a session
on another computer starts from what you pushed. It waits at most 10
seconds and never fails the session; `[projects] fetch = false` turns it
off ([chapter 4](04-configuration.md)).

## Pushing a session's work

A session's **Changes** have a Push button when its directory is in a git
repository with an `origin`. Its label says what there is to do:

- **Commit 3 files and push**: files were changed and nothing has committed
  them yet.
- **Push**: there are commits the remote does not have.
- **Pushed**: nothing to do.

The button pushes nothing by itself. It opens a dialog that shows what is
about to happen:

- the branch and the repository it goes to;
- the files that are not committed yet, and a **Commit message** for the
  one commit that will hold them. The session's title is offered, selected,
  so typing replaces it. Enter pushes; Shift+Enter starts another line;
- the commits that are not on the remote yet, newest first, each with who
  wrote it and when.

**Commit and push** (or **Push**, when there is nothing to commit) does it;
Cancel and Escape do nothing. If the push fails the dialog stays, with the
reason.

A push is never forced. If the remote has commits the branch lacks, it is
refused and says so; bring them in, then push again. It cannot run while a
turn is running. A session in a git worktree pushes its own branch; a
session started in place pushes the branch that is checked out, which may
be `main`.

Behind the button's `⋯`:

- **Push after every turn** does the same when a turn completes. It is a
  setting of the session; the app starts your next sessions with your last
  choice. A push that fails is shown where the button is.
- **Open pull request** opens the same dialog with a **Title** (the
  session's title is offered), a **Description** and **Draft**. Its button
  pushes, then opens a pull request for the branch on GitHub (or the one
  already open) through `gh`. It needs a remote on github.com and a branch
  that is not the default one, so start the session in a worktree.

Push after every turn asks nothing: it commits with the session's title.

The commands `:push` and `:pr` open the same dialogs in a session. With
words after them they act at once: `:push Fix the parser` commits with that
message and pushes, `:pr Add retries` opens the pull request with that
title. `:computers`
opens Settings > Computers ([chapter 11](11-keyboard.md)). From a terminal:

```sh
agentcode push ses_01…                    # --message "Fix the tests"
agentcode pr ses_01… --title "Fix the tests" --draft
agentcode run --auto-push "update the changelog"
```

## In Neovim

The plugin knows the computers too ([chapter 2](02-neovim.md)):

```vim
:AgentCode new on=devbox        " a session in devbox's copy of this repository
:AgentCode new codex on=devbox  " with that agent
:AgentCode push                 " or :AgentCode push fix the parser
:AgentCode pr Add retries       " the address goes in the " register
:AgentCode autopush on          " off, or nothing to say which it is
```

`on=` completes the connected computers, and clones the repository there
first when that computer has no copy; the editor stays usable while it
clones. The session picker says ` · on devbox` for a session that is not on
this computer, and "not connected" when its computer is away.
`:checkhealth agentcode` lists the computers and their status.

The files of a session on another computer are not on this one. After a
turn there, the quickfix list and `:AgentCode diff` show the diff as text
instead of opening files, and nothing local is reloaded, even when the same
path exists here.

## What this does not do yet

- A computer is reached over SSH only, not by WebSocket and token.
- Usage numbers are each computer's own; the Usage page shows this one's.
- A computer's computers are not shown: one step only.
- Uncommitted work does not move between computers. Push it.
- agentcode is not installed on the other computer for you.

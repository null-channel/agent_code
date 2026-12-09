# 11. The keyboard in the web UI and the desktop app

The web UI and the desktop app (which shows the same page in a window of its
own) can be driven entirely from the keyboard with Vim's keys: modes, `j` and
`k`, counts, the `g`, `z`, `[` and `]` prefixes, `Ctrl-w`, and a `:` command
line. The Neovim plugin needs none of this; it is Vim already
([chapter 2](02-neovim.md)), and the two use the same letters where they do
the same thing.

## On, off, and the bottom line

The Vim keys are on by default. **Settings, Keyboard** has the switch that
turns them off; the choice is kept in this browser, or in the desktop app.
With the keys off there is no mode, no bottom line and no single-key
command, and the app is used with Tab, Enter, Space, the arrow keys and Esc.

With the keys on, one thin line runs along the bottom of the window. At its
left it shows the mode (`NORMAL`, `INSERT`, `HINT`), the keys typed so far,
and short messages (`Copied`, `No turn is running`), which go at the next key
or after a few seconds. In a session its right end holds the session's usage
numbers, which the **Usage** button there hides and shows again, and says
`A request is waiting` while one is. The bottom line never lists keys.

Settings, Keyboard has a second switch, off by default: **After a prefix key,
list what can follow it**. With it on, when you pause after a prefix key
(`g`, `z`, `[`, `]`, `Ctrl-w`), a list of what can follow it appears above
the bottom line.

## A session without the pointer

`l` moves the cursor to the sidebar, on the right of the window (`h` when
you have put it on the left: Settings, Appearance, or `:sidebar left`).
There `j` and `k` go over the projects and their sessions. `l` on a project
opens the project's page with the caret already in its prompt box. Type the
prompt and press Enter to start a session with it (Shift+Enter adds a line).
Esc leaves a text box for NORMAL mode, and `i` goes back into it. A prompt
box is a small Vim editor: there the first Esc is the box's own NORMAL mode,
with Vim's keys on its text, and a second Esc leaves it
([Prompt](#prompt), below).

While the agent works, a permission request appears in the conversation and
the bottom line says that a request is waiting. Nothing moves the cursor or
the caret for you. Press `a` to allow once, `s` to allow for the session or
`d` to deny; from the prompt, press Esc first (twice from typing: once for
the prompt's own NORMAL mode, once to leave it). The key answers the request
under the cursor, else the one that has waited longest. `gr` goes to the
request from anywhere, and `r` goes into it, to move over its options or type
an answer.

When the turn has ended, `gd` on any of its rows opens the **Changes** tab at
that turn, with the cursor on the turn. `l` moves to its files, Enter opens a
file's diff, and `]c` and `[c` go from change to change, into the next file's
diff when one runs out. `gT` goes back to the Conversation tab (`gt` and `gT`
go round the session's tabs: Conversation, Changes, Usage). `i` puts the
caret in the prompt for the next turn; `Ctrl-c` stops a turn that is running.

To move between sessions, `]s` and `[s` take the next and previous one in
the sidebar's order, `Ctrl-^` (or `Ctrl-6`) the one you were in before, and
`gs` opens the session switcher: type part of a title and press Enter. A
session opens in NORMAL mode with the cursor on its last item; one with
nothing in it yet opens with the caret in its prompt.

## How it works

**Modes.** NORMAL is the default: keys are commands. INSERT is any time the
caret is in a text field (the prompt, a search box, a field in a dialog):
keys type, and Esc goes back to NORMAL. COMMAND is the `:` line. HINT is
after `f`. `Ctrl-[` is Esc everywhere. The prompt boxes have modes of their
own inside them, which the bottom line shows while the caret is there
(NORMAL, VISUAL, V-LINE, V-BLOCK, REPLACE).

**Panes and the cursor.** The window is made of panes: the main area and the
sidebar (on its right, unless you put it on the left), and in some views two
panes of their own (Changes: the turns and the files; Settings: the list of
pages and the page). `j` and `k` move inside a pane, `h` and `l` to the pane
on the left or right. The cursor is the
keyboard focus: the focus ring shows it, and Enter acts on its row. When the cursor
comes into a pane it lands on the pane's current item (the open session in
the sidebar, the shown page in the list of settings pages), else on the row
it was last on in that pane, else on the first row. When its row goes away
it lands on the nearest row left.

**Counts.** A number before a key repeats it or picks a place: `5j`, `3]s`,
`2gt` (the second tab), `12G` or `12gg` (row 12; in a conversation, turn
12).

**Sequences.** No key sequence is the beginning of another, so there is no
timeout: after `g` the app waits for the next key for as long as you take.
Esc drops a half-typed sequence.

**The command line.** `:` opens it in place of the bottom line. Tab completes
command names and their arguments (Shift+Tab goes back through the choices),
Enter runs, Esc closes the list of choices and then the line, and Up and Down
recall earlier lines. A name may be shortened while it is unique (`:sett`).

**Hint mode.** `f` puts a short label on everything on screen that can be
clicked or typed into; typing a label clicks it, or puts the caret in it.
In a dialog only the dialog is labelled. This is how you reach anything
without a key of its own: a menu, a button in a card, a model picker.

**The full list.** `?` lists the keys that work where the cursor is, then
all the others, with a filter. Settings, Keyboard lists them all.

**Where the keys do not act.** In a text field, while an input method is
composing, with Alt or Super (Command) held, and inside an open menu or
list, which keep their own keys. On a focused button, link or checkbox,
Enter, Space and the arrow keys keep their ordinary meaning; other keys are
still commands.

## Keys

The tables follow the sections of the list `?` shows, and use its wording.

### Anywhere

| Key | Does |
|-----|------|
| `:` | Command line |
| `f` | Hint mode: a label on everything you can click or type into |
| `?` or `g?` | These keys |
| `h` `l` | Pane to the left, to the right |
| `Ctrl-w h` `Ctrl-w l` | Pane to the left, to the right |
| `Ctrl-w w` | Next pane |
| `Ctrl-w p` | The pane you were in before |
| `i` or `gi` | To the prompt, or the view's first text field; in a row that holds a field, that field |
| `gr` | To the request that has waited longest: in this session, else in another |
| `gu` | Usage page |
| `g,` | Settings |
| `Ctrl-o` `Ctrl-i` | Back, forward |
| `K` | What hovering would show for the thing under the cursor, in the bottom line |
| `gs` | Session switcher: type to filter, Enter opens |
| `]s` `[s` | Next, previous session in the sidebar |
| `Ctrl-^` | The session you were in before this one |
| `gn` | New session |
| `l` | Open the sidebar, on a narrow window (from the main area's rightmost pane; `h` from its leftmost when the sidebar is on the left) |

### Moving in any pane

| Key | Does |
|-----|------|
| `j` `k` | Next, previous row |
| `gg` | First row; `12gg` goes to row 12 |
| `G` | Last row; `12G` goes to row 12 |
| `Ctrl-d` `Ctrl-u` | Half a screen down, up |
| `Ctrl-e` `Ctrl-y` | Scroll one line down, up; the cursor stays if it can |
| `Ctrl-f` `Ctrl-b` | A screen down, up (desktop app only) |
| `zz` `zt` `zb` | The cursor's row in the middle, at the top, at the bottom |
| `Enter` | Open or act on the row |
| `yy` | Copy the row's text |

A page without rows (the key list in Settings, for one) is scrolled by these
keys instead.

### Sidebar

| Key | Does |
|-----|------|
| `l` or `Enter` | Open the session; on a project, its page |
| `/` | Search the sessions (Esc goes back to the rows) |
| `zo` `zc` | Unfold, fold the project (from its heading or any of its sessions) |

On a narrow window, where the sidebar is a drawer, the key towards the main
area closes it: `h` with the sidebar on the right; with it on the left, `l`
on a row that opens nothing.

### In a session

On every tab of a session.

| Key | Does |
|-----|------|
| `gt` | Next tab of the session; `2gt` goes to the second |
| `gT` | Previous tab of the session |
| `Ctrl-c` | Stop the running turn (with text selected it copies, as always) |

### Conversation

A row is one item: your message, the agent's message, a tool call, a plan, a
notice.

| Key | Does |
|-----|------|
| `]]` | Next turn |
| `[[` | Previous turn (the start of this one first) |
| `G` | The last item, then follow the reply as it streams; `12G` goes to turn 12 |
| `Enter` or `za` | Open or close the row: a tool call's details, the reasoning, an undone turn's items |
| `zo` `zc` | Open, close the row |
| `zR` `zM` | Open, close every row |
| `gO` | Load older items |
| `gd` | The changes of the row's turn |
| `gx` | Open the row's link; with several, choose one by its label |
| `yy` | Copy the item: a message as written, a tool call's command and output |

### Requests

Each answer key is bound only while an open request offers that kind of
answer, and answers by the kind of the option, whatever its label says. The
request under the cursor is answered, else the one that has waited longest
in this session.

| Key | Does |
|-----|------|
| `a` | Allow once |
| `s` | Allow for the session |
| `A` | Always allow |
| `d` | Deny |
| `D` | Always deny |
| `r` | Into the request: move over its parts, choose, type an answer or a note |
| `x` | Dismiss the request |

Inside a request, after `r`:

| Key | Does |
|-----|------|
| `j` `k` | The next, previous part or option |
| `Enter` | Choose the option |
| `i` | Type an answer, or a note for the agent (Esc goes back to the request) |
| `Esc` | Leave the request, for where the cursor was |

The answer keys still work inside a request, and take the note you typed
with them.

### Prompt

With the Vim keys on, the prompt box of a session and the "New session" box
of a project's page are small Vim editors. If you never press Esc you will
not notice: a click, `i`, `gi` or a page that opens in the box puts you in
INSERT, where it is a text box. Enter sends, Shift+Enter adds a line, and
select all, undo, copy and paste do what they do anywhere.

Esc is the box's own NORMAL mode. The bottom line says NORMAL, the caret
becomes a block, and Vim's keys work on the prompt's text: motions (`w` `b`
`e` `0` `$` `f` `t` `gg` `G` `%`), operators (`d` `c` `y` `>` `<` `gu` `gU`)
on motions and text objects (`iw`, `a"`, `ip`), counts, registers, `u` and
`Ctrl-r`, `.`, and Visual mode (`v`, `V`). Esc again, with nothing half
typed, leaves the box for the row the cursor was on.

| Key | Does |
|-----|------|
| `Esc` | In INSERT: the prompt's NORMAL mode. In its NORMAL mode: leave the prompt |
| `Enter` | Send, in INSERT and in NORMAL (Shift+Enter adds a line in INSERT) |
| `Ctrl-s` | Send, from any mode |
| `Ctrl-p` or `Ctrl-k` | The previous prompt from the history, in INSERT and NORMAL |
| `Ctrl-n` or `Ctrl-j` | The next prompt from the history |
| `:` | In the prompt's NORMAL: the command line; afterwards you are back in the prompt, in NORMAL |
| `/` `?` | In the prompt's NORMAL: search its text (`n` and `N` go on) |
| `"+y` `"+p` | Yank to, put from the system clipboard; other yanks stay in Vim's own registers |
| `Ctrl-v` | Paste, in every mode (images come in this way) |
| `Ctrl-q` | Blockwise Visual mode |
| `Ctrl-c` | In the prompt's NORMAL: stop the running turn. In INSERT, with nothing selected: to NORMAL, as in Vim |
| `ga` | Remove the attachments (in NORMAL, the prompt's too) |
| `Ctrl-w k` | In the prompt's NORMAL: leave the prompt |

The `@` and `/` completion list opens in INSERT. While it is open, `Ctrl-p`
`Ctrl-k` and `Ctrl-n` `Ctrl-j` move in the list instead, and Esc closes the
list first. After a prompt is sent, `u` in the prompt's NORMAL brings its
text back.

With the Vim keys off, both boxes are plain text boxes; switching the
setting keeps what you have typed.

### Changes

Two panes: the turns (the whole session first) and the files of the chosen
one. Enter on a turn shows its files. A file's diff opens under it, and each
change in it is a row.

| Key | Does |
|-----|------|
| `Enter` or `za` | Open or close the file's diff |
| `zo` `zc` | Open, close the file's diff |
| `zR` `zM` | Open, close every diff |
| `]c` | Next change, into the next file's diff |
| `[c` | Previous change, into the previous file's diff |
| `]f` `[f` | Next, previous file |
| `zh` `zl` | Scroll the diff left, right |
| `R` | Reload the changes |

Reverting has no key; it is `:revert`, below.

### Usage

On the usage page and on a session's Usage tab. The totals and the turns
behind them are two panes.

| Key | Does |
|-----|------|
| `Enter` | The turns behind the total under the cursor |
| `-` | Close the turns |
| `R` | Reload |

### Settings, pickers and dialogs

Settings has two panes: the list of pages and the page. The keys act on the
page when Settings opens; `h` goes to the list, on the shown page, and `l`
there opens the page under the cursor and moves into it. On a page, and on
Settings, Projects and a project's own settings, each row wraps one control,
so `j` and `k` go from control to control and `i` types into the row's
field.

| Key | Does |
|-----|------|
| `Enter` | Act on the row's control; into its field or list |
| `Space` | Act on the row's control |

A picker (the session switcher, the directory field of Add project) and an
open menu move with the arrow keys and, with the Vim keys on, with `Ctrl-j`
`Ctrl-k` and `Ctrl-n` `Ctrl-p`; Enter chooses.

A dialog takes the keys while it is open. Esc closes it, and so does `q`
when the caret is not in one of its fields. `j` `k` `gg` `G` `Ctrl-d`
`Ctrl-u` scroll its body, Tab moves between its buttons, `f` labels only the
dialog's controls, `i` goes to its first field and `K` works as anywhere.

## Commands

Tab completes command names and, where there is a set of values to choose
from (agents, turns, models, modes, settings pages, servers), their
arguments.

| Command | Does |
|---------|------|
| `:new [agent]` | New session, with that agent chosen |
| `:sessions [text]` | The session switcher, filtered |
| `:connect [server]` | Switch to a saved server (without a name: Settings, Connection) |
| `:computers` | Settings, Computers: the other computers this server reaches |
| `:project` | The project's page |
| `:trust` | Trust the project (shows what it would load) |
| `:untrust` | Withdraw the project's trust (asks first) |
| `:stop` | Stop the running turn |
| `:respond` | Into the open request |
| `:model [value]` | Switch the model, or say which it is |
| `:effort [value]` | Switch the reasoning effort, or say which it is |
| `:mode [value]` | Switch the permission mode, or say which it is (full access asks first) |
| `:config <key> [value]` | Any option the agent offers, or say its value |
| `:attach` | Choose images to attach |
| `:attachments` | Remove what is attached |
| `:<n>` | Go to turn `n` |
| `:rename [title]` | Rename the session (without a title: the dialog) |
| `:archive` | Archive the session |
| `:fork [turn]` | A new session from this one, up to that turn |
| `:delete` | Delete the session (asks first) |
| `:diff [turn]` | The Changes tab, at that turn |
| `:revert [turn]` | Revert to before a turn (shows what changes, asks); without a turn, the latest one |
| `:push [message]` | Push the session's work, as the Push button does: a dialog shows what will be committed and pushed, and asks. With a message, commit with it and push at once |
| `:pr [title]` | Push, then open a pull request for the branch (or show the one already open): the same dialog, with the title and description. With a title, at once |
| `:usage [period] [by grouping]` | The usage page, for that period (`1d`, `7d`, `30d`, `90d`, `all`) and grouping (`day`, `agent`, `model`, `project`, `session`) |
| `:telemetry [status\|preview\|log\|on\|off]` | Telemetry settings (on and off ask) |
| `:theme [light\|dark\|system]` | Theme; without a value, say which it is |
| `:sidebar [left\|right]` | Put the sidebar on that side; without a side, say which it is on |
| `:settings [page]` | Settings, at that page |
| `:keys` or `:help` | The key list |
| `:restart` | Desktop app: restart the server on this computer that an older version of the app left running (asks first while sessions are at work) |

The session's commands work from any of its tabs; `:respond`, `:attach`,
`:attachments` and `:<n>` go to the Conversation tab first. `:rename`,
`:archive`, `:fork`, `:delete` and `:revert` need a connection with the
`operate` scope, and turning telemetry on or off needs `admin`
([chapter 7](07-remote.md#tokens-and-scopes)). A command that cannot run
where you are says `Not available here`.

## Safety

- **An answer key acts only on a request that has been on screen for at
  least half a second, and only while the window has the focus.** A key
  pressed as a request appears does nothing to it, and the bottom line says
  `Not answered: the request has only just appeared`.
- **A request never takes the cursor or the caret.** If you are typing in
  the prompt, you keep typing; the bottom line says a request is waiting.
- **`a` never types.** No key goes into the prompt in one place and answers
  a request in another.
- **What cannot be undone always asks.** Reverting, deleting a session,
  withdrawing trust, removing a saved server, switching to full access and
  turning telemetry on or off have no single key, and each asks first. The
  question opens with the focus on Cancel or on its text, never on the
  button that does it.

## In a browser and in the desktop app

Every key on this page works in the desktop app. A browser keeps a few keys
for itself, and the list `?` shows marks them `(desktop app; a browser keeps
this key)`:

| Key | In a browser | Instead |
|-----|--------------|---------|
| `Ctrl-w h` `Ctrl-w l` `Ctrl-w w` `Ctrl-w p` | `Ctrl-w` closes the tab | `h` and `l` |
| `Ctrl-f` `Ctrl-b` | Stay the browser's (find, and so on) | `Ctrl-d` `Ctrl-u` |
| `Ctrl-n` in the prompt and in pickers | Opens a new window | `Ctrl-j` |
| `Ctrl-w k` in the prompt's NORMAL | `Ctrl-w` closes the tab | Esc |
| `Ctrl-q` in the prompt (blockwise Visual) | May quit the browser | `v` or `V` |

Some browsers also switch to their sixth tab on `Ctrl-6`, which the list
does not mark; there, use `gs` or `]s` `[s` to change sessions.

## Not there yet

There are no mappings of your own, and no search inside a conversation. In
the prompt, Vim's own `:` commands (`:s`, for one) are not there: `:` is the
app's command line.

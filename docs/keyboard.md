# Keyboard

Status: signed off by the user on 2026-12-05. Round 0 (the baseline,
section 7), round one (K1 to K6: the app-wide keys) and round two (K7: the
prompt as a Vim editor, section 8) are built and merged (2026-12-05). What a
person needs to know is in the guide, [chapter 11](guide/11-keyboard.md);
the engine's interface for a view is in `clients/web/README.md`.

Since 2026-12-05 the sidebar is on the right of the main area unless a
person puts it on the left (docs/sessions-and-projects.md, section 3), so
where the text below says `h` goes to the sidebar, that is `l` by default.

Round two as built, where section 8 was silent: a click, `i`, `gi` or a page
opening in the prompt is always INSERT, so a person who never presses Esc
never meets the other modes; `:` in the prompt's NORMAL is the app's command
line; `/` and `?` there search the prompt's text; `Ctrl-v` pastes in every
mode and blockwise Visual is `Ctrl-q`; the unnamed register stays Vim's own
and `"+` is the system clipboard; `Ctrl-c` in the prompt's NORMAL stops the
turn; the editor's code is loaded with the page, not on demand. The desktop
app's `style-src 'self'` keeps out the style element CodeMirror writes; its
rules are copied into a constructed style sheet instead
(`clients/web/src/common/editor/styles.ts`), and the policy is unchanged.

Where round one came out differently from the text below (the guide and the
code are right; the sections below keep the design as it was signed off,
apart from the lines marked "as built"):

- On a settings page the keys act on the page when it opens, and `h` goes to
  the list of pages. A view with a list beside its content marks the content
  as the pane the keys act on first.
- The cursor comes into a pane at its current item (the open session, the
  shown page), then at the row it was last on, then at the first row.
- A key the half-second guard holds back does nothing to the request, and
  the bottom line says so.
- `:model`, `:effort` and `:mode` without a value say the current value.
- In the Changes tab `:diff` and `gd` put the cursor on the turn; `l` goes
  to its files.
- `Ctrl-6` is `Ctrl-^`. In the prompt and in pickers `Ctrl-j` and `Ctrl-k`
  do what `Ctrl-n` and `Ctrl-p` do, because a browser keeps `Ctrl-n`.
- In a session the usage numbers sit at the right end of the bottom line.
- The desktop app adds `:restart` (the server an older version left
  running; it asks first while sessions are at work).

Changed at sign-off, because the user wants no unasked-for help about keys
on screen (2026-12-04: "get rid of all the help text around enter and shift
enter. I don't need or want it."):

- The list of what can follow a prefix key (2.3) is off by default, with a
  switch of its own.
- The bottom line does not name a request's keys (3.4). Help about keys is
  what `?` and Settings > Keyboard show when asked, and nothing else.

Decided with the user on 2026-12-03:

- A session opens in Normal mode. A new session with nothing in it yet opens
  in the prompt.
- The prompt box gets real Vim editing, as a second round after the app-wide
  keys.
- The Vim keys are on by default, with a switch in Settings that turns them
  off.

This page covers the web UI (`clients/web`) and therefore the desktop app,
which shows the same page. The Neovim plugin already is Vim.

## 1. Goals

1. Everything the app can do can be done without a mouse.
2. It is based on Vim: modes, the usual motions, the usual prefixes (`g`, `z`,
   `[` and `]`, `Ctrl-w`), a `:` command line. Someone who knows Vim should
   guess most keys before reading this page.
3. Where the app and the Neovim plugin do the same thing, they use the same
   key (`a` allows once, `gO` loads older items, `Ctrl-c` stops the turn).
4. A single key never does something that cannot be undone, with one
   exception that has its own guard: answering a request (section 4).
5. With the Vim keys switched off, the app is still fully usable with Tab,
   Enter, Space, the arrow keys and Esc. That is the baseline, and it is
   fixed first.

## 2. Model

### 2.1 Modes

| Mode | When | Keys |
|------|------|------|
| NORMAL | The default. | Keys are commands. |
| INSERT | The caret is in a text field: the prompt, a search box, a field in a dialog. | Keys type. `Esc` goes back to NORMAL. |
| COMMAND | After `:`. | A command line at the bottom of the window, with completion. `Enter` runs, `Esc` cancels. |
| HINT | After `f`. | Every control on screen gets a short label; typing a label activates that control. `Esc` cancels. |

The mode is shown at the bottom left of the window, as in Vim (section 5).
`Ctrl-[` is `Esc` everywhere.

In round two the prompt has modes of its own (NORMAL, INSERT, VISUAL inside
the text); section 8.

### 2.2 Panes and the cursor

The window is made of panes: the sidebar and the main area. Some views have
two panes of their own (Changes: the turns and the files; Settings: the list
of pages and the page). One pane has the cursor at a time.

- `j` and `k` move the cursor inside a pane; `h` and `l` move to the pane on
  the left or right.
- The cursor is the keyboard focus, not a drawing of one: the row under the
  cursor is the focused element. So Enter and Space act on it, the focus ring
  shows it, and a screen reader follows it.
- Each pane remembers where its cursor was.
- The cursor is never nowhere. When the row or button it was on goes away
  (Send becomes Interrupt, a dialog closes, the route changes), it lands on
  the nearest thing in the same pane.

`Ctrl-w h`, `Ctrl-w l`, `Ctrl-w w` and `Ctrl-w p` do the same moves in the
desktop app. In a browser `Ctrl-w` closes the tab and a page cannot stop
that, so nothing depends on it and the help says so.

### 2.3 Key sequences

- No sequence is the beginning of another, so there are no timeouts: `g`
  waits for the next key for as long as it takes.
- Keys typed so far show next to the mode. A small list of what can follow
  (as which-key shows) appears after a short pause only when its switch on
  Settings > Keyboard is on; it is off by default.
- A count works where it means something: `5j`, `3gt`, `12G`.
- `Esc` drops a half-typed sequence.

### 2.4 Where the keys do not act

- In a text field (that is INSERT), and while an input method is composing.
- With Alt or the Super/Command key held: those stay the system's.
- On keys a browser keeps for itself (`Ctrl-w`, `Ctrl-t`, `Ctrl-n`). Every
  key on this page works in the desktop app. Each one a browser will not
  give up has another way here (`h` `l` for `Ctrl-w`, `Ctrl-j` `Ctrl-k` for
  `Ctrl-n` `Ctrl-p`), and the help marks it.
- On a focused button, link, checkbox or select, Enter, Space and the arrow
  keys keep their ordinary meaning; the other keys are still commands.

### 2.5 What Esc does

The first that applies:

1. A completion list is open: close it.
2. A half-typed sequence, HINT or COMMAND: cancel it.
3. A dialog or picker is open: close it (as today).
4. The caret is in a text field: leave it, to NORMAL.
5. Otherwise nothing.

## 3. Keys

### 3.1 Anywhere in NORMAL

| Key | Does |
|-----|------|
| `:` | Command line (3.10) |
| `f` | Hint mode (3.11) |
| `?` or `g?` | The keys for where you are, then all of them |
| `h` `l` | Pane to the left, to the right |
| `i` or `gi` | To the prompt (INSERT). In a view without a prompt: to its first text field |
| `gs` | Session switcher: type to filter, Enter opens (3.9) |
| `]s` `[s` | Next, previous session in the sidebar's order |
| `Ctrl-^` | The session you were in before this one |
| `gr` | To the request that has waited longest: in this session, else in another |
| `gn` | New session |
| `gt` `gT` | Next, previous tab of the session (Conversation, Changes, Usage); `2gt` goes to the second |
| `gu` | Usage page |
| `g,` | Settings |
| `Ctrl-o` `Ctrl-i` | Back, forward through where you have been |
| `Ctrl-c` | Stop the running turn (when no text is selected; with a selection it copies, as always) |
| `K` | What hovering would show for the thing under the cursor: the full date, a number cut short, what an option means |

`a` is not a way into the prompt. It allows a request (3.4), and a key that
sometimes types and sometimes approves is an accident waiting to happen.

### 3.2 Moving in any pane

| Key | Does |
|-----|------|
| `j` `k` | Next, previous row |
| `gg` `G` | First, last row; `12G` goes to row 12 (in a conversation, turn 12) |
| `Ctrl-d` `Ctrl-u` | Half a screen down, up |
| `Ctrl-e` `Ctrl-y` | Scroll one line, the cursor stays if it can |
| `zz` `zt` `zb` | Put the cursor's row in the middle, at the top, at the bottom |
| `Enter` | Open or act on the row |
| `yy` | Copy the row's text |

`Ctrl-f` and `Ctrl-b` (a whole screen) work in the desktop app. In a browser
they stay the browser's.

When scrolling takes the cursor's row off screen, the cursor moves to the
nearest row still on screen, as in Vim.

### 3.3 Conversation

A row is one item: your message, the agent's message, a tool call, a plan, a
notice.

| Key | Does |
|-----|------|
| `]]` `[[` | Next, previous turn |
| `G` | The last item, and follow the reply as it streams |
| `Enter` or `za` | Open or close the row: a tool call's details, the reasoning, the items of an undone turn |
| `zo` `zc` | Open, close |
| `zR` `zM` | Open, close everything |
| `gO` | Load older items |
| `gd` | The turn's changes (the Changes tab, at this turn) |
| `gx` | Open the row's link; with several, hint mode over just those links |
| `yy` | Copy the item: the message as written, or the tool call's command and output |

### 3.4 Requests

The same letters as the Neovim plugin, and bound only while an open request
offers that kind of answer.

| Key | Does |
|-----|------|
| `a` | Allow once |
| `s` | Allow for the session |
| `A` | Always allow |
| `d` | Deny |
| `D` | Always deny |
| `r` | Into the card: `j` `k` move over its parts and options, Enter chooses, `i` types an answer or a note, Esc leaves |
| `x` | Dismiss |

The request under the cursor is answered, else the one that has waited
longest in this session. While one is open the bottom line says that a
request is waiting; it does not name the keys. The guard is in section 4.

### 3.5 Prompt

Round one: an ordinary text box.

| Key | Does |
|-----|------|
| `i` `gi` (NORMAL) | Into the prompt |
| `Enter` | Send. `Shift+Enter` adds a line |
| `Ctrl-s` | Send (the plugin's key for any mode) |
| `Ctrl-p` `Ctrl-n` | Previous, next prompt from the history, as in the plugin; the arrow keys do it as today. As built: `Ctrl-k` `Ctrl-j` do the same |
| `Esc` | Leave the prompt |
| `ga` (NORMAL) | Remove the attachments |

The model, the effort and the mode are changed with `:model`, `:effort` and
`:mode`, or with hint mode.

### 3.6 Sidebar

Rows are projects and their sessions, then what is under them (Add project,
Usage, Settings). A project's heading has a fold button and a menu (Move up,
Move down, Archive project); a session's row has a menu beside its link
(Rename…, Archive). With the Vim keys off they are reached with Tab and
opened with Enter, Space or the down arrow (round 0, built).

| Key | Does |
|-----|------|
| `Enter` or `l` | Open the session; on a project, its page |
| `/` | Search the sessions (the search box) |
| `zo` `zc` | Unfold, fold a project (today: the fold button) |

A project's page (built on 2026-12-04, after this design) is a prompt box
that starts a session, with the agent, model and effort beside it, over the
project's sessions. The prompt box is the view's prompt (`i`, `gi`), the
sessions are rows, and the page's menu is reached with hint mode.

### 3.7 Changes

Two panes: the turns (the whole session first), and the files of the chosen
one. A file's diff opens under it, and its changes are rows too.

| Key | Does |
|-----|------|
| `Enter` (turns) | Show that turn's files |
| `Enter` or `za` (files) | Open or close the file's diff; `zo` `zc` `zR` `zM` as in the conversation |
| `]c` `[c` | Next, previous change, as in Vim's diff mode; it opens the next file's diff when one runs out |
| `]f` `[f` | Next, previous file |
| `zh` `zl` | Scroll the diff sideways |
| `R` | Reload |

Reverting is `:revert`, which shows what would change and asks, as the button
does.

### 3.8 Usage

| Key | Does |
|-----|------|
| `Enter` | The turns behind the total under the cursor |
| `-` | Back: close the turns |
| `R` | Reload |

These three are the plugin's keys for its usage window. The period and the
grouping: `:usage 7d`, `:usage 30d by model`, or hint mode.

### 3.9 Settings, forms, dialogs

- Settings: the list of pages is a pane (`j` `k`, `l` into the page; as
  built, the keys act on the page first and `h` goes to the list). In a
  page, `j` and `k` move from one control to the next, Enter and Space act on
  it, `i` types into a text field.
- A dialog takes the keys while it is open. With the caret in one of its
  fields it is INSERT, and Esc closes the dialog, as today. With nothing to
  type (a confirmation, the trust preview), `j` `k` `Ctrl-d` `Ctrl-u` `G`
  scroll it, Tab moves between its buttons, `f` gives hints inside it, and
  `q` closes it like Esc.
- A picker (sessions, models, modes) is a text field over a list: type to
  filter; `Ctrl-j` `Ctrl-k`, `Ctrl-n` `Ctrl-p` or the arrows move; Enter
  chooses.

### 3.10 Command line

`:` then a command; Tab completes names and arguments. The names are the
Neovim plugin's `:AgentCode` subcommands.

| Command | Does |
|---------|------|
| `:new [agent]` | The new-session dialog, the agent chosen |
| `:sessions [text]` | The session switcher |
| `:stop` | Stop the running turn |
| `:respond` | Into the open request |
| `:model` `:effort` `:mode` `[value]` | Switch among what the session offers |
| `:config <key> [value]` | Any option the agent offers |
| `:rename [title]` `:archive` `:fork [turn]` | The current session (new: see below) |
| `:delete` | Delete the current session (asks; new) |
| `:diff [turn]` | The Changes tab |
| `:revert [turn]` | Revert (shows what changes, asks) |
| `:push [message]` `:pr [title]` | Push the session's work; open a pull request (where the session's computer can). Each opens the dialog that shows what will go and asks; with words after it, it acts at once |
| `:usage [1d\|7d\|30d\|90d\|all] [by day\|agent\|model\|project\|session]` | The usage page |
| `:attach` | Choose images to attach |
| `:attachments` | Remove what is attached |
| `:project` `:trust` `:untrust` | The session's project and its trust |
| `:connect [server]` | Switch server |
| `:computers` | Settings, Computers |
| `:telemetry [status\|preview\|log\|on\|off]` | Telemetry |
| `:theme [light\|dark\|system]` | Theme |
| `:settings [page]` | Settings |
| `:keys` or `:help` | The key list |
| `:<number>` | Go to that turn |

A command that needs an answer opens the same dialog the button opens.

Renaming and archiving a session are in the session's menu since 2026-12-04;
`:rename` and `:archive` do what those entries do. Forking and deleting have
no button in the app; the command line is where the app gets them, because
the server already does the work.

### 3.11 Hint mode

`f` puts a one- or two-letter label on everything on screen that can be
clicked or typed into. Type the label: a button or link is activated, a text
field gets the caret. It is how the long tail is reached without a key of its
own, and why goal 1 can be promised. In a dialog it covers the dialog only.

## 4. Safety

- **Requests.** An answer key acts only on a request that has been on screen
  for at least half a second, and only while the window has focus. A request
  that appears as you type a key is not answered by that key. (The desktop
  app's link dialog already waits the same half second before its Open
  button works.)
- **`a` never types.** There is no key that enters the prompt in one
  situation and approves in another.
- **Focus is not moved for you.** A request appearing does not take the
  cursor or the caret. In INSERT you keep typing; the bottom line says a
  request is waiting, and `gr` goes to it. Today a new request takes the
  focus even out of the prompt you are typing in; that stops, with the Vim
  keys on or off.
- **A slip in hint mode costs nothing.** Every button that destroys something
  asks first. One does not today (removing a saved server), and it will.
- **Things that cannot be undone ask.** Reverting, deleting a session and
  withdrawing trust have no single key: they are `:` commands and each opens
  its confirmation. The confirmation's default is the safe answer.
- **Nothing is answered by label.** The keys answer by the kind of the
  option, as the plugin's do.

## 5. What you see

- **One bottom line** for the whole window. At its left end the mode
  (`NORMAL`, `INSERT`, `HINT`) and the keys typed so far; messages appear
  there (`no open request`). In a session the Usage button and numbers follow
  on the same line. `:` turns the line into the command line.
- **The cursor** is the focus ring on the current row.
- **`?`** opens the keys for the current view first, then the rest, with a
  filter.
- **Settings > Keyboard**: the switch (on by default, kept in this browser or
  app install), the switch for the list of what can follow a prefix key (off
  by default), and the key list.
- With the switch off there is no mode, no bottom line of ours and no
  single-key command.

## 6. How it is built

For the builders. Paths are in `clients/web/src`.

- **`keys/`** (new) holds the engine and nothing about any one screen: the
  parser for key sequences and counts, the mode store, the registry that
  views add their keys and commands to, the bottom line, the command line,
  hint mode, the help overlay, and the Settings page. It is one more member
  of the app's services (`AppServices`), reached with a hook. Views register
  keys for a scope and drop them when they unmount.
- **One listener**, on `window`, in the capture phase, so it runs before the
  dialogs' own (`Dialog.tsx` listens on `document` in capture and stops
  Escape there). While a modal dialog is open (found in the page by
  `aria-modal`, which also covers the desktop app's own dialogs), only the
  dialog's scope is live and Escape is left to the dialog. A key a field or
  widget has already handled (`defaultPrevented`) is left alone, and so are
  the prompt's own keys, menus, tab lists and native controls.
- **Rows are found in the page.** A pane marks itself and its rows with data
  attributes, and the engine's list behaviour (`j`, `k`, `gg`, `G`, counts,
  `zz`, the cursor memory) works on any pane that does. A view writes code
  only for what is its own.
- **The cursor is focus.** Rows are focusable (`tabindex="-1"`, the current
  one `0`), so the Tab order still enters each pane once.
- **The conversation supplies its own rows**, because only the rows near the
  screen exist in the page. Next and previous come from the timeline's row
  model, not from the page; the list's handle learns to say where a row is.
  Scrolling writes the scroller's `scrollTop` (never the virtualiser's
  `scrollToIndex`, which keeps steering for several frames), so following
  the stream, the anchoring and loading older items keep working; `G` is the
  existing jump to the latest. The cursor's row stays mounted, or gets the
  focus back when it is drawn again.
- **Features stay separate.** The timeline, the composer and the review
  features register their own keys; nothing in `keys/` names them.
- **Tests.** The parser and the mode store are tested alone. Each view's keys
  are tested through the rendered view. The desktop walk gets a second run
  that never uses the pointer: new session, a prompt, a permission answered,
  the diff, a revert, usage, settings. That run passing is what "everything
  by keyboard" means.

## 7. Rounds

| Round | Package | What | Paths in `clients/` |
|-------|---------|------|---------------------|
| 0 | K0 | The baseline, below | `web/src` (not `keys/`), `desktop/src` |
| 1 | K1 | `keys/`: the engine and its interface, the bottom line, `:`, `f`, `?`, `K`, the switch and its Settings page, the keys of 3.1 and 3.2 | `web/src/keys`, `web/src/app/App.tsx`, `context.ts`, `frame/`, `web/src/common/hooks/keys.ts`, the web README's keyboard section |
| 1 | K2 | Sidebar, session switcher, dialogs and pickers, settings, the project page | `web/src/app` (not `frame/`, `session/`), `web/src/common` |
| 1 | K3 | Conversation, requests, prompt | `web/src/features/timeline`, `features/composer`, `common/components/VirtualList.tsx`, `app/session` |
| 1 | K4 | Changes, usage, the settings pages of the review feature | `web/src/features/review`, `features/projects` |
| 1 | K5 | The desktop shell's own dialogs and the pointer-free walk | `desktop` |
| 1 | K6 | The guide's keyboard page, written after the code it describes is merged | `docs/guide` |
| 2 | K7 | The prompt as a Vim editor (section 8) | `web/src/features/composer` |

K0 and K1 do not touch the same files and run together. K1's interface is
reviewed before K2, K3 and K4 are built on it; those three then run in
parallel and are merged one at a time. K5 comes after them.

### Round 0: the baseline

What a keyboard cannot do today, found by reading every control in the app on
2026-12-03. All of it is fixed with the Vim keys off as well as on.

1. **Focus never lands nowhere.** After a route change it goes to the main
   area. After a dialog closes it goes back to what opened it, or to the main
   area when that is gone. After a menu entry is chosen it goes back to the
   menu's button. When the focused control disappears (Send becoming
   Interrupt, "Show the other N lines", a link in the waiting bar, the turns
   panel closing), it goes to the nearest thing that is left.
2. **Dialogs.** The body scrolls from the keyboard, up as well as down (today
   only a "More below" button scrolls, and only down). Tab cannot leave an
   open dialog (today Shift+Tab can, from a dialog with no fields). The
   desktop app's link and telemetry dialogs behave like the others.
3. **Menus.** The down arrow opens one; Tab closes it.
4. **The sidebar drawer on a phone.** Opening it moves the focus into it,
   Esc closes it, Tab stays inside.
5. **Scroll areas with nothing focusable inside** can be scrolled: the
   conversation itself, tool output, code blocks, diffs, usage tables,
   Markdown tables, the revert dialog's file list, the telemetry preview.
6. **The completion list** scrolls its current entry into view.
7. **A request does not take the focus out of a text field** you are typing
   in. It is announced instead.
8. **What only hovering shows** is shown on focus too, where the thing can be
   focused: numbers cut short, what a permission option means, full dates,
   a project's directory.
9. **Removing a saved server asks first.**

## 8. Round two: the prompt as a Vim editor

The text box becomes CodeMirror 6 with `@replit/codemirror-vim` (both MIT;
checked on 2026-12-03 at versions 6.0.2 and 6.4.0).

- `i` puts you in the prompt in INSERT; Esc goes to NORMAL inside the prompt,
  where motions, operators, text objects, counts, registers, `u`, `Ctrl-r`,
  `.` and Visual mode work on the prompt's text.
- Enter in the prompt's NORMAL sends, as in the plugin. `Ctrl-s` sends from
  any mode. In INSERT, Enter still sends and Shift+Enter adds a line.
- Esc in the prompt's NORMAL leaves the prompt for the app's NORMAL.
  `Ctrl-w k` does too, in the desktop app.
- `@` and `/` completion, the history, pasted and dropped images and the
  attachment list work as they do in the text box.
- With the Vim keys switched off, the prompt is the plain text box.

## 9. Not in round one

- Finding text inside a conversation (`/`, `n`, `N`). The conversation is
  drawn a screenful at a time, so this is a search over the session's items
  and a feature of its own. `/` is kept free for it.
- Your own mappings. Space is left unbound for them.
- Marks, macros, registers outside the prompt, `.` outside the prompt.
- `:q` and friends. Closing the window stays the window's business.

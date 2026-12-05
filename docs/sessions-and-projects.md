# Session titles, project folders, adding a project

Status: built and merged (P0 to P6), with the fixes from an independent
review; not yet tried against a real Codex or Claude. Designed on 2026-12-04 from four requests ("generate a
session name with a cheap model from the first prompt", "the folders should
collapse", "rearrange them and archive them", "show the valid directories
while I type") while the person who asked was away. The choices made for them
are in section 1, so they can be checked first.

## 1. Choices to check

1. **A session gets a title in two steps.** At once, the first line of the
   first prompt (no model involved, so it always works). Then the agent's own
   title replaces it when one arrives. A title a person typed is never
   replaced.
2. **Who makes the model's title.** The agent the session runs on, not the
   server: the server has no model of its own to call, and the people this is
   for run Codex and Claude on subscriptions with no API key configured.
   - Claude Code already titles its sessions with a small model; the bridge
     passes that title on. It costs nothing extra.
   - Codex does not, as far as its interface shows. The Codex driver asks for
     a title in a separate, unsaved thread on the cheapest model the account
     offers. That is one small extra request per new session, on the Codex
     account, recorded as its own usage row ("title") so the numbers stay
     honest.
   - An ACP agent's title is used when the agent sends one.
   - The native agent asks its provider, in a request of its own.
   - Where an agent makes a request of its own (Codex, native), two settings
     under the agent's config entry control it: `titles = false` turns it
     off, and `title_model` names the model instead of the cheapest one.
3. **"Rearrange them and archive them" is read as the project folders.**
   Sessions could already be archived by the server, but the app had no
   control for it, so it gets one, and a rename with it: a generated title
   needs a way to be corrected.
4. **The order and the archive are the server's**, not one browser's: every
   client and every window sees the same sidebar. Collapsing a folder is
   only how one window looks, so it is kept in that browser.
5. **An archived project comes back by itself when it is used**: adding its
   directory again, or starting a session in it.
6. **Listing directories needs the same right as adding a project**
   (`operate`). Such a client can already add any directory as a project and
   read it, so this shows it nothing it could not reach. Read-only clients
   cannot use it.

## 2. Session titles

- `session/create` with a `title`, and `session/update`, set a person's
  title. Nothing automatic ever changes one.
- **Provisional title.** When a turn starts in a session that has no title,
  the server sets the title from that prompt: the first line that has text,
  whitespace collapsed, cut at a word to at most 60 characters, with `…`
  when cut. A prompt with no text gets none. So a session made before this
  existed is named by its next prompt. The server remembers (in memory, not
  in the store) that this title is provisional.
- **The agent's title.** A driver session may send one `session_title` event
  (section 6). The server uses it when the session's title is absent or
  still the provisional one, after tidying it: one line, no surrounding
  quotes, no final full stop, at most 80 characters. After that the title is
  no longer provisional. When the event carries `usage`, the server writes a
  usage row with purpose `title`, whether or not it used the title. Only the
  first such event of a session counts, for the title and for the row.
- **What a title may contain.** A prompt can be pasted and an agent's title
  is model output, which a repository's files can steer. Neither kind of
  title carries control characters (so no terminal escape sequence) or the
  characters that reorder text, a title of only invisible characters counts
  as none, and only the first 1,024 characters of the line are looked at.
- A driver names a session at most once, on the first turn, never for a
  resumed session, and not at all when the session was opened with a title
  (`OpenParams.title`).
- Both steps travel as the existing `session.updated` and `session.changed`
  events, so every client shows the title without a change of its own.
- There is no server-wide switch. The provisional title costs nothing, and
  an agent's own title request is turned off per agent (`titles = false`).
- A title request never delays or fails a turn: it runs beside the first
  turn, gives up quietly after a time limit, and stops when the session
  closes.

Not verified by the build: the titles Codex and Claude really return. Tests
call no real agent, so the first real title is seen by the first person who
starts a session. For Claude in particular: the SDK announces no title in
its message stream, so the bridge reads `customTitle` from the SDK's
`getSessionInfo` for a few seconds after the first turn and once more after
the second. That `customTitle` carries Claude Code's generated title (or a
rename made in Claude Code) is read from the SDK's code, not seen in a real
session; whether Claude Code names sessions it runs for the SDK, and how
soon, is not known. When it does not, a Claude session keeps the provisional
title.

## 3. Project folders in the sidebar

Added on 2026-12-05, from "make the 'projects' on the right hand side",
"when I click on a project I should be able to click anywhere in the bar,
not right on it's name" and "the name of the project should be larger then
the sections":

- **The sidebar's side.** The sidebar is on the right of the main area. This
  is a reading of the first request, made while the person who asked was
  away; Settings > Appearance > Sidebar and `:sidebar left` put it on the
  left, and the choice is kept in the browser
  (`agentcode.web.sidebar.side`). The sidebar and the main area are drawn in
  the order they are seen, so Tab and the keys `h` and `l` follow the eye.
- **A project's heading is a bar.** A click anywhere on it opens the
  project's page, as its name does; the fold control and the menu keep their
  own clicks. The bar is marked while the project's page or settings show.
  The name is larger than a session's title (15 px to 14 px), in a bar 36 px
  tall.

- **Collapse.** Each project's heading has a fold control. The state is kept
  in the browser per server and project (with "Show all", under
  `agentcode.web.sidebar.folds.v1`, at most 300 folders). A collapsed project
  still shows its name, how many sessions it has, and its "needs answer"
  count. Searching shows matching sessions whether or not their project is
  collapsed.
- **Rearrange.** Drag a project's heading with the pointer, or use "Move up"
  and "Move down" in the heading's menu. The new order goes to the server
  (`project/reorder`).
- **Archive a project.** "Archive project" in the heading's menu. It leaves
  the sidebar with its sessions; nothing is deleted. Settings > Projects
  lists archived projects with "Unarchive".
- **Archive or rename a session.** Each session row has a menu: "Rename…"
  and "Archive". A project's settings list its archived sessions with
  "Unarchive".
- **No title field when starting a session** (asked for on 2026-12-04): the
  web app's new-session dialog and project page send no title. The session
  is named automatically (section 2) and renamed from its menu.
- **The model and effort of a new session** (asked for on 2026-12-04): the
  project's page and the new-session dialog show the agent's models and the
  efforts of the model shown, beside the agent. What they show goes with
  `session/create` as `config`, the agent's default included, so the model
  shown is the model the session runs on; a pick is remembered per agent
  in the browser, so the next session starts on it. They come from
  `agent/list` (`models` and the `model` and `effort` options), which an
  agent has once the server has checked it. An agent's default there is
  what a session of it starts on, not what its catalog calls the default:
  for Codex, the model and effort of its own configuration (reported on
  2026-12-04: the page showed the catalog's default while sessions ran on
  the configured model).
- **A project's page starts a session** (asked for on 2026-12-04, after the
  first use): clicking a project's name opens a prompt box for a new session
  in it. A prompt and Enter create the session and send the prompt; the
  agent offered is the one the project last used. What the page used to
  show (trust, archiving, archived sessions) is the project's settings,
  reached through "Project settings" in the project's menu, where settings
  a project gets later belong too.
- Every one of these can be done from the keyboard (docs/keyboard.md,
  round 0): the menus open with Enter, Space or the down arrow.

## 4. Adding a project

The directory field suggests directories as you type, from the server's
machine (`project/browse`).

- An empty field suggests what is in the home directory. `~/` is understood
  everywhere a project's directory is typed, including `project/add`.
- Down and Up move through the suggestions; nothing is chosen until you
  move, so Enter keeps its meaning. Enter takes a chosen suggestion; with
  none chosen it adds the project.
- Tab completes as a shell does: it takes a chosen suggestion, else extends
  what you typed as far as all suggestions agree, and takes the only one
  left. With nothing to complete, Tab moves on as usual, so the field never
  traps the focus; Shift+Tab always goes back.
- Taking a suggestion adds a `/` and the next level is suggested at once.
- Esc closes the list; a second Esc closes the dialog. Typing opens the list
  again.
- A suggestion that is a git repository is marked, and so is one that is
  already a project. When there are more than the list shows, it says to
  keep typing.
- Against a server that does not know `project/browse` (an older one), or
  from a read-only connection, the field works as before, without
  suggestions.

## 5. Protocol (client side)

All additions; `PROTOCOL_VERSION` stays 1.

`Project` gains:

| Field | Type | Meaning |
|-------|------|---------|
| `archived` | bool, absent when false | Left out of what a person browses. Clients filter; `project/list` returns archived projects too |
| `position` | integer, absent until arranged | Place among the projects, lowest first. Projects without one come after those with one, by name |

`project/list` returns projects by position, then by name.

| Method | Scope | Params | Result |
|--------|-------|--------|--------|
| `project/update` | operate | `{project_id, archived?, idempotency_key?}` | `{project}` |
| `project/reorder` | operate | `{project_ids, idempotency_key?}` | `{projects}`: every project, in the new order |
| `project/browse` | operate, changes nothing | `{path, limit?}` | `{directory, entries: [{name, path, git}], truncated}` |

- `project/reorder`: the listed projects take positions 0, 1, 2… in the order
  given; the others follow in the order they had, and get positions too. An
  unknown or repeated id is `invalid_params`.
- `project/browse`: `path` is what has been typed. It must be absolute or
  begin with `~` (the home directory of the server's user); empty means
  `~/`. Everything up to the last `/` is the directory listed (`directory`
  in the result, absolute); what follows is the beginning of a name. Entries
  are that directory's child directories (links to directories included)
  whose names begin with it, ignoring case unless it has a capital letter;
  names beginning with `.` only when it begins with `.`. Sorted by name;
  `limit` defaults to 50, at most 200; `truncated` says there were more.
  `git` is true when the entry has a `.git`. A directory that does not exist
  or cannot be read gives no entries, not an error.
- `project/add`: `root` may begin with `~/`. Adding the directory of an
  archived project unarchives it and returns it.
- `session/create` in an archived project unarchives the project.
- `project.changed` gets two more reasons: `updated` (archived or
  unarchived) and `reordered` (its position changed).

## 6. Driver protocol

| Addition | Shape | Meaning |
|----------|-------|---------|
| Event `session_title` | `{title, usage?}` | The agent named the session. `usage` is what making the title cost when the driver made a model call of its own for it; absent when it cost nothing extra |
| `OpenParams.title` | string, absent when none | The session's title when it was opened with one. A driver that can name sessions does not, when this is present |

No new driver method: by the rule in agents.md a new behaviour is an event
first.

## 7. Store

Migration 4: `project.archived` (integer, not null, default 0) and
`project.position` (integer, null until arranged).

## 8. Work packages

| Package | What | Paths |
|---------|------|-------|
| P0 | The contracts of sections 5 to 7, the mock driver's `session_title`, the generated files | `crates/ac-protocol`, `schema`, `packages/protocol`, `crates/ac-store`, `crates/ac-driver-api`, `fixtures`, `crates/ac-fixtures`, `docs/protocol.md`, `docs/agents.md` |
| P1a | Server: the provisional title, the agent's title, the `title` usage row | `crates/ac-server/src/actor`, `crates/ac-usage` |
| P1b | Server: `project/update`, `reorder`, `browse`, `~`, unarchiving on use; the CLI's project list | `crates/ac-server` (not `src/actor`), `crates/ac-workspace`, `crates/ac-cli/src/commands`, `crates/ac-cli/src/cli.rs` |
| P2 | Codex: the title thread, `thread/name/updated` | `crates/ac-driver-codex`, `crates/ac-cli/src/serve` |
| P3 | Claude: pass the harness's title on; the driver SDK's helper; the driver host | `drivers/claude`, `packages/driver-sdk`, `crates/ac-driver-ext` |
| P4 | ACP's title; the native agent's title | `crates/ac-driver-acp`, `crates/ac-agent` |
| P5 | Web: folders, menus, reorder, archive, rename, archived lists; the client store | `clients/web/src/app` (not the add-project files), `clients/web/src/features/projects`, `packages/client` |
| P6 | Web: the directory field | `clients/web/src/app/sidebar/AddProject*.tsx`, `clients/web/src/common/components/PathField*` |

P0 is reviewed before the others start. P1a to P4 run in parallel on it. P5
and P6 start once the fixes to the keyboard baseline are merged, because the
menus and the suggestion list depend on them.

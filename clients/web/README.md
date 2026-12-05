# @agentcode/web

The web UI: React, Vite and Tailwind on `@agentcode/client`. Served by the server at `/`
and wrapped by the desktop app.

- Owners: **A5** (the shell: everything outside `src/features/`), **A6** (`src/features/timeline`),
  **A7** (`src/features/composer`), **A8** (`src/features/review`). See `docs/build-plan.md`.
- Governed by: `docs/clients.md` sections 3 to 5, `docs/protocol.md`, `docs/metrics.md` section 1.

## Build, run, check

```sh
pnpm --filter @agentcode/web build     # -> clients/web/dist (hashed assets, relative paths)
agentcode serve --listen 127.0.0.1:7433 --web clients/web/dist

pnpm --filter @agentcode/web dev       # http://localhost:5173, proxying /ws and /healthz to
                                       # AGENTCODE_SERVER (default http://127.0.0.1:7433)

just check-pkg web                     # typecheck, Biome, Vitest, driver-name lint
```

The first load is React plus the app (about 100 kB gzipped). The Markdown renderer and
the syntax highlighter are separate chunks, loaded when first needed. Routes live in the
URL hash (`#/s/ses_…`), so any static file server works and nothing in a route is sent to
a server. No telemetry, no analytics, no error reporting, no fonts or anything else from
other hosts.

## Layout

```
src/
  main.tsx            browser entry: mount(document.getElementById("root"))
  index.ts            exports for embedding (mount, App, createServices) and the extension types
  styles.css          Tailwind and the colour tokens (bg, surface, raised, fg, muted, line,
                      accent, danger, warn, ok), light and dark
  app/                the shell (A5): frame, router, theme, connections, sidebar, session
                      route, settings route
  extensions/         types.ts: the extension points; registry.ts: finds the features
  common/             shared pieces for every feature (A5); import from "../../common"
  features/
    timeline/         A6
    composer/         A7 (composer and requests)
    review/           A8 (review, usage, settings)
  test/               test helpers: fake server, scenario server over fixtures/, renderApp
```

## Extension points

A feature is a directory `src/features/<id>/` with an `index.ts` (or `index.tsx`) that
exports `feature`:

```ts
import { defineFeature } from "../../extensions/types";

export const feature = defineFeature({
  id: "<id>",                      // must equal the directory name
  session: { ... },                // slots, tabs and header actions in the session route
  routes: [ ... ],                 // top-level pages
  settings: [ ... ],               // pages under Settings
  sidebar: [ ... ],                // entries in the sidebar
  global: [ ... ],                 // components mounted once on every route
});
```

The registry (`src/extensions/registry.ts`) finds every `src/features/*/index.ts(x)` at
build time with `import.meta.glob`. Nothing is listed by hand, so **a feature never edits
a shared file or another feature's files**. It writes only inside its own directory, and
imports shared pieces from `src/common` and types from `src/extensions/types`. A feature
does not import from another feature.

### Who owns what

| Directory                           | Owner | Must provide                                                  |
| ----------------------------------- | ----- | ------------------------------------------------------------- |
| `src/features/timeline`             | A6    | `session.timeline`                                            |
| `src/features/composer`             | A7    | `session.composer` and `session.requests`                     |
| `src/features/review`               | A8    | anything below: tabs, routes, settings pages, sidebar entries |
| everything else under `clients/web` | A5    |                                                               |

Each directory holds a **working placeholder** today, so the app is usable end to end.
Replace the placeholder files; keep `index.ts` exporting `feature` with the slots you own
filled. A slot filled by two features goes to its owner (`SLOT_OWNERS` in the registry),
with a console warning.

### Session slots and their props

The session route (`#/s/<session id>`) mounts, top to bottom: the header (title, agent,
status, header actions, and the session's own menu: "Rename…" and "Archive", or for an
archived session an "Archived" marker with "Unarchive"), the tab bar when any feature adds a tab, on the "Conversation"
tab the **timeline** (scrolls, fills the space), the **requests** (above the composer)
and the **composer**, and last, on every tab, the usage strip: the six usage numbers
behind a "Usage" button that hides and shows them. The choice is kept in the browser
(`agentcode.web.session.usage.v1`).

In the prompt box Enter sends and Shift+Enter adds a line. That is not a setting, and
nothing on the screen says it: there is no line of help under a prompt box, in a session
or on a project's page.

On small screens the session stays usable: the timeline keeps at least
`clamp(4rem, 22dvh, 10rem)`, the request cards are at most half the window and give way
first (their content scrolls), the usage strip starts closed on phones and on windows
under 700 px tall unless the person chose otherwise (`short:` variant, `useMediaQuery`),
and below 28rem of height the whole view scrolls with the prompt box last. Checked at phone sizes and at the desktop
app's smallest window by `clients/desktop/e2e/small-screens.ts`.

Every session component receives `SessionFeatureProps`:

| Prop                 | Type                  | What                                                                                                                                                                                                                                   |
| -------------------- | --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `view`               | `SessionView`         | The session's live, immutable view from the session store: `turns` with their `items`, `orphans`, `requests`, `openRequests`, `runningTurn`, `hasOlder`, `sync`, `usage`, `config`. It changes identity only when its content changes. |
| `session`            | `Session`             | `view.session`, never null here.                                                                                                                                                                                                       |
| `capabilities`       | `Capabilities`        | `view.capabilities`, never null here. Show and hide controls from these.                                                                                                                                                               |
| `call`               | `AgentClient["call"]` | The typed call function: `call("turn/start", { session_id, input })`. Replies about the session update `view` by themselves.                                                                                                           |
| `client`             | `AgentClient`         | For `client.loadOlder(sessionId)` and other non-call operations.                                                                                                                                                                       |
| `scopes`             | `Scope[]`             | Without `operate`, hide controls that act.                                                                                                                                                                                             |
| `serverCapabilities` | `ServerCapabilities`  | `workspace.checkpoints`, `workspace.worktrees`.                                                                                                                                                                                        |

Every contributed component (slots, tabs, header actions, routes, settings pages, sidebar
dialogs, global components) is mounted inside an error boundary: one that throws while
rendering shows a short notice in its own place, and the rest of the app keeps working.

The components mount only after the session's snapshot has arrived. The frame subscribes
and unsubscribes; a feature never calls `session/subscribe` itself.

```ts
session: {
  timeline: Timeline,                       // ComponentType<SessionFeatureProps>
  requests: RequestCards,
  composer: Composer,
  tabs: [{ id: "changes", label: "Changes", order: 10,
           visible: (p) => p.serverCapabilities.workspace.checkpoints,
           component: ChangesTab }],         // at #/s/<session>/changes
  headerActions: [{ id: "fork", component: ForkButton }],   // render null to hide
}
```

### Routes

```ts
routes: [{ path: "/usage/:day", title: "Usage", component: UsagePage }];
```

`component` receives `RouteProps`: `params` (from `:name` segments, and `*` for a trailing
`/*`), `connection` (`ConnectionInfo | null`: `client`, `call`, `server` (the
`initialize` result) and `scopes`; null until connected once) and `serverView` (projects,
sessions, agents). Paths under `/s/`, `/p/` (a project's page) and `/settings` are the frame's and are refused, as
is a path another feature already took. Link with `<Link to="/usage">` or
`navigate("/usage")` from `src/common`.

### Settings pages

```ts
settings: [{ id: "telemetry", title: "Telemetry", order: 40, component: TelemetryPage }];
```

Reached at `#/settings/<id>`. `component` receives `SettingsPageProps`: `connection`
(null while not connected). The frame's own pages, Servers (order 0) and Appearance (10),
come first; a feature page reusing their ids is dropped. `visible: (props) => boolean`
leaves a page out (Access without the `admin` scope); its address then says it is not
available.

### Sidebar entries

```ts
sidebar: [
  { id: "usage", label: "Usage", icon: "chart", to: "/usage" }, // a link
  { id: "probe", label: "Check agents", dialog: ProbeDialog }, // or a dialog
];
```

A dialog component receives `SidebarDialogProps`: `close`, `connection`, `serverView`.
Use `Dialog` from `src/common`.

### Global components

```ts
global: [WaitingRequestsPopover]; // receives GlobalProps: connection, serverView, openSessionId
```

Mounted once in the frame on every route; render nothing when there is nothing to show.

## Shared pieces (`src/common`)

Import from `src/common/index.ts`:

- Components: `Button`, `IconButton`, `Dialog`, `Menu`, `Tabs`/`TabPanel`, `Tooltip`,
  `VirtualList`, `TextField`, `SelectField`, `StatusBadge`/`StatusDot`, `Link`,
  `RelativeTime` (updates itself; `useNow` for the shared clock), `ErrorBoundary`, `cx`.
- `PathField`: a directory field for a path on the server's machine, with shell-style
  suggestions from `project/browse` (Down and Up choose, Enter or Tab takes, Tab alone
  completes as far as the suggestions agree, Esc closes the list). Both add-project forms
  use it. Against a server without `project/browse`, or without the `operate` scope, it is
  a plain text field.
- `VirtualList`: measured, variable row heights; `follow` keeps the end in view while it
  is there; `onAtEndChange(atEnd)`; `handleRef` gives `scrollToEnd()`, `isAtEnd()` and the
  scroll `element`; rows added or removed above keep the reader's place (anchored on a
  measured row); `onReachStart` for paging; without a viewport height it shows the newest
  `flatLimit` rows (plus `pinnedStart` leading rows) plainly. Measurements are kept while
  the rows' keys are the same.
- Text to approve: `Revealed` (inline) and `ExactText` (a block: numbered lines, wrapped,
  drawn left to right in character order, with its line count) show control characters,
  bidirectional controls, zero-width characters and long runs of spaces as named markers
  (`revealPieces`, `countHidden`, `revealPlain`). Use them for anything a person approves.
- Trusting a project (`src/common/trust`): `TrustProvider` (mounted by the app) and
  `useTrust()` to open the trust dialog (`openTrust(projectId)`) and to read which projects
  stopped being trusted while the page was open; `TrustBanner`, `TrustMarker`,
  `OriginBadge`, `TrustRefusal` (in place of an `invalid_state` error while the project
  needs trust, `isTrustRefusal`), `RevokeTrustButton`, `ConfigPreview` (a
  `project/config` answer, every value drawn exactly; the project's permission rules and,
  under each agent, the agent's own rules, allow rules first, then ask and deny, then
  effects this app does not know in a marked group of their own, with a warning for an
  agent that defaults to full access or auto and, from an older server that sends only
  the `permission_rules` flag, a notice naming the agent's file; `PreviewSummary` counts
  the project's and the agents' allow rules together and the agents that will not ask)
  and `useProjectAgents(projectId)`
  (`agent/list` as the project sees it). The dialog never opens by itself; its confirm
  fetches the preview again and refuses if it changed, then calls `project/trust` with an
  idempotency key.
- Icons: `Icon` by name, `ToolKindIcon`, `toolKindIcon`, `toolKindLabel` (by `tool.kind`,
  with a fallback for kinds this version does not know).
- `Markdown`: for untrusted text (agent output). Raw HTML is dropped, only absolute
  `http`, `https` and `mailto` links survive (`safeUrl`), links open in a new tab with
  `noopener noreferrer` (or go to the embedding application's `openLink`, see Embedding),
  and images are never loaded: they become links. `UntrustedLink` is that link on its own:
  use it for any other link built from untrusted text.
- Wording: `useWording()` gives the sentences an embedding application may replace (where
  servers and tokens are kept, what to call "this browser"); use it rather than writing
  "this browser" or "local storage" in a component. Loaded lazily: the
  plain text shows until then, and stays if the chunk cannot be loaded.
- `CodeBlock`: plain text at once, highlighted (lowlight, rendered as React elements, no
  HTML strings) when the highlighter chunk has loaded. Code longer than `HIGHLIGHT_LIMIT`
  (100 000 characters) stays plain, so a huge block cannot freeze the page. The pieces for
  other renderers (the diff viewer): `loadHighlighter`, `renderHast`, `HighlightTree`.
- `APP_VERSION`: this web UI's version.
- Formatting: the six usage numbers and their labels from `@agentcode/client`
  (`formatUsage`, `usageRows`, `USAGE_LABELS`, `formatCost`, ...) and time
  (`formatRelativeTime`, `formatDate`, `formatDateTime`, `formatClock`).
- Hooks: `useClient`, `useConnectionStatus`, `useConnectionInfo`, `useServerView`,
  `useSessionView(sessionId)`, `useStore(store)`, `useApp`.
- Capabilities: `hasCapability(caps, name)` / `useCapability(caps, name)` (a boolean is
  itself, a level is on unless `none`, a list is on unless empty), `supportsPermissionMode`,
  `hasScope`.
- Actions: `useAction()` runs one control's call (`busy`, `error`, `run`, `clear`); the
  failure is shown next to that control, and nothing stays busy after it.
  `actionErrorMessage(err)` is the server's message, or `OLDER_SERVER` ("This server is
  older than the app. Restart the server to use this.") for `method_not_found`.

Nothing in the app checks an agent's or a driver's name: controls appear or hide from
capabilities (`scripts/lint-driver-names.sh` enforces it).

### The keyboard

Everything works with Tab, Shift+Tab, Enter, Space, the arrow keys, Page Up and Down, Home,
End and Escape (docs/keyboard.md, round 0). The pieces that keep it so:

- The focus never falls to the page body. After a route change it goes to the main area
  (`<main data-main-area>`), unless it is already in the new page or in a text field
  (`useRouteFocus`). A dialog gives it back to what opened it, or to the main area when
  that is gone. `useFocusRescue(onLost)` on an element hands the focus on when the focused
  control inside goes away (Send becoming Interrupt, "Show the other N lines", the turns
  panel closing).
- `useFocusTrap(open, ref, { onEscape, initialFocus })` is the keyboard side of anything
  modal: `Dialog`, the phone's sidebar drawer and the desktop shell's own dialogs. Tab and
  Shift+Tab stay inside from wherever the focus is (elements under `hidden` or `inert` are
  skipped), Escape closes the top one only and never while an input method is composing.
  A `Dialog` starts on a button marked `data-autofocus` (the safe answer of a
  confirmation), else its first field, else its body.
- A box that scrolls is a Tab stop while its content does not fit, named for what it holds:
  `ScrollArea` (a `div` or `pre`), or `useScrollArea(ref, label)` on an element of your own.
  A dialog's body is one; the conversation itself always is.
- `Menu`: the down or up arrow on its button opens it; Tab closes it and moves on; choosing
  an item returns the focus to the button.
- What a `title` shows on hover is shown on focus too: `Tooltip` (hover and focus) or
  `Tooltip focusOnly` next to a `title` the element keeps.
- A request that opens takes the focus only when the focus is not in a text field; from
  a text field it is announced in a polite live region instead.
- Removing a saved server, or forgetting the page server's token, asks first.

## Sidebar, sessions and projects

The sidebar (`src/app/sidebar`) lists the projects in the server's order (`position`, then
name; `ServerView.projects` is kept in it) with their sessions, newest first. Archived
projects are left out with their sessions, here, in the new-session dialog and wherever a
project is offered; Settings > Projects lists them in a section of their own with
"Unarchive", and a project's pages say it is archived, with "Unarchive".

- **Folders.** Each project heading has a fold button (`aria-expanded`). A collapsed
  project shows its name, its number of sessions and how many need an answer. Collapsed and
  "Show all N" are kept in this browser, per server and project, under
  `agentcode.web.sidebar.folds.v1` (`{ "<server id>": { "<project id>": { "c": 1, "a": 1,
  "t": <ms> } } }`, only folders that differ from the default, at most 300, the oldest
  dropped first; anything malformed is ignored). While a search is typed every match shows,
  collapsed or not, and nothing stored changes. "Other sessions" (an unknown project's)
  folds too.
- **Arranging.** Drag a heading to a new place (a line marks where it lands), or use "Move
  up" and "Move down" in its menu ("More actions for <name>"). Either calls
  `project/reorder` with the projects shown, in their new order. The order asked for is
  shown until the call settles, so the server's one-by-one `reordered` events cannot make the
  sidebar jump; the client applies the answer to the store (`applyServerReply`). After a
  move the focus stays on the project's menu button.
- **Archiving a project**: "Archive project" in the same menu (`project/update`). The focus
  goes to the next project's heading, the one before, or the main area. The menu's first
  item, "Project settings", opens the project's settings; a connection without the
  `operate` scope gets that item alone.
- **A session's row** is its link and, beside it, its menu ("More actions for <title>"):
  "Rename…" opens a dialog (Enter saves, Escape cancels, an empty title is refused, a
  failure keeps what was typed) and "Archive" (`session/update`) removes the row; when it
  was the open session the app goes to its project's page. The menu button shows on hover,
  on keyboard focus and always on touch screens. The link keeps `data-session-id`,
  `data-status` and `aria-current`.
- **No title is asked for** when a session is started, in the new-session dialog or on a
  project's page: `session/create` goes without one, the server names the session from its
  first prompt and the agent's title follows. "Rename…" changes it afterwards.
- **A project's page** (`#/p/<id>`, what its name in the sidebar opens; `app/project/
  ProjectStart.tsx`) starts a session in it: a prompt box that has the focus when the page
  opens, the agent (the one the project's last session used, when it can still be started;
  the new-session dialog offers the same), "New git worktree" where the server and project
  allow it, and "Start session". Enter with a prompt creates the session (`session/create`
  without a title, so the server names it from the prompt) and goes to it; the prompt is
  handed to the session's own composer (`queueFirstPrompt` / `takeFirstPrompt` in
  `common/first-prompt.ts`), which sends it as the first turn, so a failure shows there
  with the text kept. Shift+Enter adds a line; Enter in an empty box does nothing; the
  button with an empty box opens an empty session. What is typed is kept per project while
  the app is open. Below are the project's sessions. Its menu ("More actions for <name>")
  has "Project settings" and "Archive project".
- **Model and effort of a new session**, on a project's page (beside "Agent") and in the
  new-session dialog (under the agents; `app/session/StartPickers.tsx`, logic in
  `start-config.ts`). The model choices are the agent's `model` option (else its `models`);
  the efforts follow the model shown (its `ModelInfo.efforts`, labelled from the `effort`
  option; else the `effort` option's choices), so changing the model never keeps an effort
  it lacks. Each shows, in order, the pick, the value remembered for the agent, the agent's
  default, or "Default". What a picker shows goes as `session/create`'s `config`
  (`{ model?, effort? }`), the agent's default included: a default that is only shown can
  differ from what the agent starts on, and then the page says one model while the session
  runs another. A picker on "Default" sends nothing. What was picked (or remembered and
  used again), not a default, is remembered per
  agent under `agentcode.web.start-config.v1` (`{ "<agent id>": { "model", "effort", "t" }
  }`, at most 50 agents, anything malformed ignored; `start-memory.ts`); a remembered value
  the agent no longer offers is ignored. Changing the agent drops the picks. An agent
  without models or such options shows no pickers.
- **A project's settings** (`#/p/<id>/settings`, `ProjectSettings.tsx`), reached from that
  menu and the sidebar's: its trust and what is loaded from its own configuration,
  archiving, and its archived sessions (fetched with `session/list` and `include_archived`,
  then kept right from the server feed) with "Unarchive" for each. Settings a project gets
  later belong here.

Every one of these calls can fail: the server's message shows next to the control used,
and against a server older than these methods the message says to restart the server. Each
works from the keyboard (menus open with Enter, Space or the down arrow), in the phone's
drawer too, where Escape closes an open menu or dialog before the drawer.

## Connections

Servers (name, WebSocket URL, token) are kept in `localStorage` under
`agentcode.web.servers.v1`, with one marked current. When the page was served over
HTTP(S), the page's own origin (`ws(s)://<host>/ws`) is offered first as the server
`page`. Adding a server takes an address (`host:port`, `http(s)://` or `ws(s)://`; `/ws`
is added when the path is empty; credentials and query strings are refused) and a token, a
one-time pairing code (redeemed with `auth/pair/redeem` for a token, which is stored), or
nothing. The server is checked before it is saved. Tokens go only into `initialize`,
never into a URL. Each change to the list is made to what storage holds at that moment,
and changes made in another tab are picked up (`storage` events), so tabs never undo each
other's servers; the current server is each tab's own.

The status is always visible: a line in the sidebar (and the top bar on phones), and a
banner over the main area while not connected, with the reason, the countdown to the next
attempt, and Retry (and Change token when the server refused).

## Embedding (desktop)

```ts
import { mount } from "@agentcode/web";
const unmount = mount(element, {
  pageServer: null,
  initialServers: [{ name: "This computer", url: "ws://127.0.0.1:7433/ws", token }],
  clientInfo: { name: "agentcode.desktop", version, kind: "desktop" },
  // The host's own addresses, opened by its own `connectorFor`:
  addresses: {
    parse: (input) => (input.startsWith("ssh://") ? input : null), // typed text -> address
    needsNoToken: (url) => url.startsWith("local://") || url.startsWith("ssh://"),
    hint: "ssh://<host>",
  },
});
```

With `addresses`, the server dialog accepts the host's forms, and for an address that
needs no token it asks for none; the Servers page and the connection banner offer no
token controls for it.

Two more options let the host take over what would be wrong inside it:

```ts
mount(element, {
  // Every activation of a link from untrusted text (click, Enter, middle click) comes here
  // with its address (as safeUrl kept it) and its visible text; the page opens nothing.
  openLink: ({ url, text }) => host.openInBrowser(url, text),
  // Sentences that would be false in the host; each one left out keeps the browser's.
  wording: {
    serverStorage: "Servers are kept in the app's data directory, and tokens in …",
    tokenStorage: "Tokens are kept in your system's credential store.",
    thisClient: "this app",
  },
});
```

Without them nothing changes: links open in a new tab, and the Servers page and server
dialog say tokens are kept in this browser's local storage (`DEFAULT_WORDING`).

## Tests

Vitest with Testing Library in jsdom. Every test runs on the in-memory transport; there
is no network and no browser. `src/test/scenario-server.ts` plays a recorded scenario
from `fixtures/` to the whole app and checks each call (params included) against the
recording; `src/test/fake-server.ts` scripts a server by hand.

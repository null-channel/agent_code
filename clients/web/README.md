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
  keys/               the Vim keys' engine (K1); reached through common/hooks/keys.ts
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

The full-width title bar holds the session title and its actions and session search. The session menu offers Rename and Archive, or Unarchive for an archived session.
Search filters the project sidebar. On phones the search button opens the drawer with the
search field focused.

The session's tab bar holds the agent, model, changes toggle and live status alongside
Conversation and any feature tabs. On Conversation, the **timeline** scrolls above the
**requests** and **composer**. The usage strip appears below every tab. Its Usage button
shows or hides the six usage numbers. The browser remembers that choice
(`agentcode.web.session.usage.v1`).

When an agent delegates work, open **Subagents** from the session tabs or
the count beneath the selected session in the sidebar. Each task shows its
turn, status, steps and any pending requests. Select one to see the input,
output and nested activity reported by the driver. **Answer in conversation**
returns to the request cards. Counts cover loaded history and exclude undone
turns. **Load earlier history** retrieves another page from that session.

Drag the border of the project sidebar, turn changes, or prompt box to resize it.
The navigation panes in Settings and Changes resize the same way. Sizes are saved on
this device. Focus a divider and use the arrow keys for keyboard resizing, or
double-click it or press Enter to restore its default size.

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
(null while not connected). The frame's own pages, Connection (id `servers`, order 0),
Computers (`computers`, 5, listed only where the server relays other computers) and
Appearance (10), come first; a feature page reusing their ids is dropped. `visible: (props) => boolean`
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
  a plain text field, and so it is while `suggest` is false. `machineId` lists another
  computer's directories (`project/browse {machine_id}`), and marks that computer's
  projects.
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
- A question the agent asks while continuing to work stays above the prompt without taking
  focus. Choose an option or type a reply before the turn ends. Dismiss closes the card
  without sending an answer.
- With the Vim keys off, a blocking request takes focus only when focus is outside
  a text field; from a text field it is announced in a polite live region instead. With the
  Vim keys on it never takes the focus: it is announced, and the bottom line says that a
  request is waiting.
- Removing a saved server, or forgetting the page server's token, asks first.

The Vim keys build on this: see "Keyboard: the Vim keys" below.

## Keyboard: the Vim keys

Press `?` in app Normal mode for navigation and panel shortcuts at the top of the searchable reference.
Start typing to filter by key or description. Try `attention` or `hold g`.

Hold `g` and press `j` (next) or `k` (previous) to browse sessions in sidebar order.
Use `h` (previous) and `l` (next) while holding `g` to browse sessions needing attention.
Tap or hold a direction to move the highlight. Release `g` to open the selected
conversation, or press Esc to cancel. Passing over a session leaves it unread.

Press `]a` to cycle through sessions needing attention on the current server. Errors
come first, then questions and permission requests, then finished turns you haven't
read. Each group starts with the least recently updated session. Use `[a` to go
backward. Both keys wrap around. Use `gr` to go straight to a pending request.

Use `:project` to open the current session’s project and `i` to start a project prompt.
In app Normal mode, `Ctrl-O` steps back through pages on the current server and
`Ctrl-I` moves forward. Press `Ctrl-6` (or `Ctrl-^`) to toggle between the last two
pages, including sessions, projects, Settings and Workflows. The Back button in
the top bar follows the same history.

In Conversation, press `gc` in app Normal mode to show or hide the current turn’s diff.
It opens on the left on wide windows (1280px and up). From the conversation, `h` moves
into changes and `l` moves back from changes to the conversation. On narrower windows
it starts closed and opens below the conversation. Use `gb` to show or hide the project
sidebar on any page. On a phone this opens or closes the drawer. The header and sidebar
also have buttons for these actions. The app remembers explicit changes-pane and sidebar
column choices. From the prompt, press Esc twice to use these keys while typing.

The design is `docs/keyboard.md`. The engine is `src/keys/` (K1); views and features reach
it only through **`src/common/hooks/keys.ts`** (import from `"../../common/hooks/keys"`,
never from `src/keys` or `src/app`). Nothing in the engine names a screen: each view
declares and binds its own keys. The keys are on by default; Settings > Keyboard turns them
off (kept in the storage `App` was given, `agentcode.web.keys.enabled`), and then there is
no mode, no bottom line, no single-key command, and the app is exactly the round-0 app.

**Stable** (K2 to K4 build on it): everything exported from `common/hooks/keys.ts`, the
data attributes in `KEY_ATTRS`, and the rules below. Anything else in `src/keys` may change.

### How a key is dispatched

One `keydown` listener on `window`, in the capture phase, so it runs before the page's own
handlers. It takes a key only when a live binding wants it; any other key goes on to the
page untouched. It never acts:

- in INSERT: the focus is in a text field or editable content, or an input method is
  composing (a `<select>` is not a text field);
- with Alt or Super/Command held, on Tab, or on a key something already `preventDefault`ed;
- inside a `menu`, `menubar`, `listbox`, `tree`, `grid` or `treegrid` (they keep all keys);
- on Enter, Space or an arrow key while a button, link, input, select, summary or anything
  with a control role (`tab`, `option`, `checkbox`, ...) has the focus. Other keys there are
  commands.

While a modal dialog is open (anything with `aria-modal="true"`, the desktop shell's own
dialogs too) only registrations scoped inside it are live, plus the engine's dialog keys:
`j` `k` `gg` `G` `<C-d>` `<C-u>` scroll its body (or move over rows marked in it), `f`
hints inside it, `i` goes to its first field, `K`, and `q` closes it like Esc. Escape is
always the dialog's.

Escape, in order: drops a half-typed sequence; else, with no dialog open, runs a view's
`<Esc>` binding if one is live; else is left to the page (a dialog closes on it). In a text
field Escape is heard last (bubble phase): if nothing used it (a completion list, a dialog),
the field is left for NORMAL and the cursor goes to the field's row, else its pane's
remembered row, else the main area's first pane.

**Who goes first.** For the focus where it is: registrations scoped to an element holding
the focus (the deepest first), then view registrations (the latest mounted first), then
the engine's own keys. A handler returns `false` to decline: the next binding of the same
keys tries, and if none takes the key it goes to the page. So a view can take over `G` or
Enter in its pane, or bind `a` only while a request is open.

**Sequences and counts.** No timeouts: no binding may be the beginning of another anywhere
it could be live with it (`g` and `gg` together would make `gg` unreachable; `zo` next to
`zz` is fine). A count (`5j`, `3gt`, `12G`) comes in `ctx.count`; it is null when none was
typed. The keys typed so far show in the bottom line.

**Notation** (Vim's): `j`, `G`, `gg`, `]s`, `g,`, `<C-d>`, `<C-w>h`, `<C-^>`, `<CR>`,
`<Esc>`, `<Space>`. Shifted characters are written as typed (`G`, `?`, `A`). `<C-S-x>` is
Ctrl+Shift+x. `Ctrl-[` arrives as `<Esc>`. Mark keys a browser keeps for itself (`<C-w>`,
`<C-n>`, `<C-t>`, `<C-f>`) with `browser: true`; they still work in the desktop app, and
each needs another way in a browser.

### Defining and binding keys

A map is declared once, at module level; it carries the words the help shows. All maps of
the build are listed by `?` and Settings > Keyboard, mounted or not. A component binds the
keys it handles with `useKeys` while it is mounted:

```tsx
import { defineKeys, paneAttrs, rowAttrs, useKeys } from "../../common/hooks/keys";

export const CONVERSATION_KEYS = defineKeys({
  section: "Conversation", // the help's heading
  keys: {
    "]]": "Next turn",
    "[[": "Previous turn",
    za: "Open or close the row",
    gx: "Open the row's link",
    "<C-f>": { help: "A screen down", browser: true },
  },
});

function Timeline() {
  const pane = useRef<HTMLDivElement>(null);
  useKeys(
    CONVERSATION_KEYS,
    {
      keys: {
        "]]": ({ count, row }) => goToTurn(row, count ?? 1),
        // Bound only while it holds; else the key goes on to the next binding or the page.
        za: { when: () => hasFoldableRows, run: ({ row }) => toggle(row) },
        // Return false to decline (the engine's own binding, or the page, gets the key).
        gx: ({ row }) => (row === null ? false : openLinks(row)),
      },
    },
    { scope: pane }, // live while the focus is inside `pane`; omit for the view's keys
  );
  return (
    <div ref={pane} {...paneAttrs("timeline")}>
      …
    </div>
  );
}
```

`KeyContext` is `{ count, target, row, pane, say }`: the count or null, the focused element,
its row (`data-keys-row`) and pane (`data-keys-pane`, or the open dialog), and `say` (a
bottom-line message). A key without a handler in `useKeys` is not bound by that component.
`useKeys(map, handlers, { enabled: false })` unbinds without unmounting. Handlers are read on
every key, so they may close over the latest props.

Keys that hold on every route (`gs`, `]s`, `gn`, `gr`, `:usage 7d`) are bound by a component
in `Feature.global`, which is mounted once on every route.

### `:` commands

Commands sit in the same map and are bound the same way. `complete` gets the arguments so
far, the last being the word under the caret ("" after a space); return every value that
fits the earlier ones, the engine keeps those starting with the word. Tab completes (one
choice fills in, several fill in what they share and then go round; Shift+Tab goes back),
Enter runs, Esc closes the list and then the line, Up and Down recall earlier lines. A name
can be shortened while it is unique (`:set`).

```tsx
export const USAGE_KEYS = defineKeys({
  section: "Usage",
  commands: {
    usage: { args: "[7d|30d|all] [by day|agent|model|project|session]", help: "The usage page" },
    "<number>": "Go to that turn", // NUMBER_COMMAND: a line that is a number
  },
});

useKeys(USAGE_KEYS, {
  commands: {
    usage: {
      run: ({ argv, say }) => {
        if (argv[0] !== undefined && !PERIODS.includes(argv[0])) {
          say(`No such period: ${argv[0]}`, { error: true });
          return;
        }
        navigate(usagePath(argv));
      },
      complete: (argv) =>
        argv.length === 1 ? PERIODS : argv.length === 2 ? ["by"] : argv.length === 3 ? GROUPS : [],
    },
    "<number>": ({ args }) => goToTurn(Number(args)),
  },
});
```

`CommandContext` is `{ args, argv, target, say }`; `target` is what had the focus before
`:`, and the command's liveness is judged from there (a command scoped to a pane works when
`:` was typed in that pane). Return `false` to decline; a thrown error or a rejected promise
is shown as an error in the bottom line. An unknown name says `Not a command: :x`; a name
some map defines but nothing binds here says `Not available here: :x`. A view's command
with the same name as one of the engine's (`usage`) comes first and replaces it in the help.

### Panes, rows and the cursor

The cursor is the focus. Mark a pane and its rows; the engine gives the list keys to any
marked pane (`j` `k` `gg` `G` and counts, `<C-d>` `<C-u>`, `<C-e>` `<C-y>`, `zz` `zt` `zb`,
Enter, `yy`, and `<C-f>` `<C-b>` in the desktop app), `h` `l` and `<C-w>h` `<C-w>l`
`<C-w>w` `<C-w>p` between panes, and remembers each pane's row by the pane's name.

```tsx
import { activateAttrs, paneAttrs, rowAttrs } from "../../common/hooks/keys";

<nav {...paneAttrs("settings-pages")}>
  {pages.map((p) => (
    <div key={p.id} {...rowAttrs(p.id, { copy: p.title })}>
      <Link to={…}>{p.title}</Link>                  {/* Enter clicks the row's first link */}
      <button {...activateAttrs} onClick={…} />     {/* or what is marked with activateAttrs */}
    </div>
  ))}
</nav>
```

- `paneAttrs(name)` is `data-keys-pane`; `rowAttrs(id, { copy })` is `data-keys-row` (a
  stable id) and `data-keys-copy` (what `yy` copies; default the row's text).
- The engine sets `tabindex`: 0 on the pane's current row, -1 on the others, so Tab enters
  each pane once. Do not set `tabIndex` on rows yourself. With the keys off it removes what
  it set. A row may itself be a link or button; then Enter and Space are the control's.
- Panes are taken in document order, which is left to right in this app. A pane holding other
  panes (the main area holds a view's panes) is passed through to the one marked
  `paneAttrs(name, { primary: true })`, else to its first one: a view with a list beside its
  content marks the content, so the keys act on it when the screen opens and `h` goes to the
  list. The frame marks the sidebar column (`sidebar`) and the main area (`main`), in the
  order they are seen (the sidebar last when it is on the right). A pane
  without rows is scrolled by the list keys.
- The cursor comes into a pane at its current item (the row that is or holds
  `aria-current`: the open session, the shown page), else at the row it was last on, else at
  the first row.
- The cursor is never nowhere: when its row goes away the focus goes to the row now at its
  place in the same pane, else the pane, else the main area.
- `i` and `gi` go to a field inside the cursor's row, else the view's prompt, else the
  first text field of the main area (of the dialog, in one). So a settings page whose rows
  wrap its controls gets "`j` `k` from control to control, `i` types into the field".
- Enter on a row clicks its `activateAttrs` element, else its first link, else declines.
  `KEY_ATTRS.hint` (`data-keys-hint`) puts an element that is no button, link or field in
  hint mode.

### A pane that supplies its own rows

A virtualised list has only the rows near the screen in the page. It marks its pane and its
drawn rows as above and supplies a `RowModel`; `j` `k` `gg` `G` and counts then move through
the model, and the engine focuses what `reveal` returns. `<C-d>` `<C-u>` `<C-e>` `<C-y>`
scroll the box that holds the cursor's row (writing `scrollTop`) and pick a drawn row on the
next frame; `zz` `zt` `zb` use the cursor's row, which the pane keeps mounted.

```tsx
import { type RowModel, useRowModel } from "../../common/hooks/keys";

const model: RowModel = {
  step: (from, n) => ids[clamp(ids.indexOf(from) + n)] ?? null,
  first: () => ids[0] ?? null,
  last: () => ids.at(-1) ?? null,
  numbered: (n) => firstItemOfTurn(n), // optional: what `12G` means here (default: row 12)
  // Make the row exist and be in view (set scrollTop), then give its element: at once, or
  // a promise resolved after the list has drawn it.
  reveal: (id) => drawn(id) ?? scrollTo(id).then(() => drawn(id)),
};
useRowModel(paneRef, model); // the model may change every render
```

### The view's prompt, the bottom line, messages, hints, the help

```tsx
import {
  promptAttrs, useBottomLineSlot, useKeyEngine, useKeyMode, useKeysEnabled,
} from "../../common/hooks/keys";

<textarea {...promptAttrs} />                 // `i` and `gi` go here (data-keys-prompt)

// The bottom line's slot (its right end). Null while the keys are off: draw it in place then.
const slot = useBottomLineSlot();
const strip = <UsageStrip … inline={slot !== null} />;
return slot !== null ? createPortal(strip, slot) : strip;

const keys = useKeyEngine();                  // every member does nothing while the keys are off
keys.say("no open request");                  // a short message in the bottom line
keys.say("Could not stop the turn", { error: true });
keys.hint(linksOf(row));                      // hint mode over these; its label clicks one
keys.hint(linksOf(row), (el) => open(el));    // …or does this instead
keys.openHelp();                              // the help, as `?` opens it
keys.openHelp("conversation");                // with its filter set
keys.run("diff 3");                           // runs a `:` command as if typed
keys.enterPane(paneElement);                  // the cursor into a pane just drawn: its row, else its first
keys.focusRow(rowElement);                    // the cursor onto a row just drawn or revealed
keys.leaveField(fieldElement);                // out of a text field, as Esc does
keys.openCommand();                           // the command line, as : does; the focus comes back after
keys.showFieldMode("VISUAL");                 // a field with modes of its own: its mode in the bottom line
useKeysEnabled();                             // whether the Vim keys are on
useKeyMode();                                 // "NORMAL" | "INSERT" | "COMMAND" | "HINT" | null
```

**One screen asking for what another owns.** Features do not import each other. A key
that needs another feature's screen runs that feature's command: the conversation's `gd`
is `keys.run("diff " + turn)`, and the review feature's `:diff`command does the rest.
A command a feature offers to the others is registered from a component that is mounted
whenever it can be used (a`Feature.global` component, or one in the session's header),
not only while its own screen is open.

The bottom line is one thin line: the mode, the keys typed so far, a message (gone on the
next key, or after a few seconds), and the slot. It never lists keys, and nothing else may
put help about keys on screen: help about keys is `?` and Settings > Keyboard only. Keep
messages short (`no open request`, `Copied`). More than one component may fill the slot;
they appear in mount order.

### The prompt editor (round two)

While the Vim keys are on, both prompt boxes (a session's, `features/composer/PromptBox.tsx`,
and a project's page, `app/project/ProjectStart.tsx`) are **`PromptEditor`** from
`src/common/editor` (import from `"../../common/editor"`): CodeMirror 6 with
`@replit/codemirror-vim`, loaded with the app (not lazily: a page that opens with the caret
in its prompt takes keys at once). With the keys off the boxes are the plain `<textarea>` of
round 0. The draft is the box's state, so switching the setting keeps it.

```tsx
<PromptEditor
  value={text}
  onChange={(text, caret) => setText(text)} // typed changes only, not `value` echoing back
  onKey={(k) => {
    // every key before Vim; true: taken
    // k: key and modifiers, mode ("insert" | "replace" | "normal" | "visual" | "visual-line"
    // | "visual-block"), pending (a Vim command half typed), caretOnFirstLine,
    // caretOnLastLine, empty
    if (
      k.key === "Enter" &&
      !k.shiftKey &&
      (k.mode === "insert" || (k.mode === "normal" && !k.pending))
    ) {
      send();
      return true;
    }
    return false;
  }}
  onSequence={() => removeAttachments()} // `ga` in its NORMAL mode
  onPaste={(e) => {}} // preventDefault() keeps the paste's text out
  onMode={(mode) => {}}
  onCaret={(at) => {}}
  rows={2}
  labelledBy={labelId}
  placeholder="Ask the agent"
  disabled={false}
  attributes={{ id, role: "combobox", "aria-expanded": "false" }} // on the content element
  className="rounded-md border border-line bg-surface focus-within:outline-2 focus-within:outline-accent"
  handle={ref} // focus(), setCaret(at)
/>;
```

What the editor does itself, the same in every box:

- It is in INSERT whenever it gets the focus (a click, `i` or `gi`, hint mode, a page
  opening with the caret in it). Focus that only comes back keeps the mode: the command line
  closing, the window being refocused, Vim's own `/` line handing it back.
- Esc in INSERT or Visual enters the prompt's NORMAL mode. Esc there cancels a
  half-typed command or leaves the prompt. In a session it jumps to the latest
  item and follows new replies, just like `G` or `:latest`. Use `<C-w>k` in the
  prompt's NORMAL mode to return to the previous row instead.
- `:` in its NORMAL (or Visual) mode opens the app's command line (`keys.openCommand()`);
  Vim's own ex line is not used. The focus comes back to the editor, still in NORMAL.
- `<C-v>` is the browser's paste in every mode (Vim never hears it); blockwise Visual is
  `<C-q>`. `<C-[>` is Esc (the engine sends it on as one).
- It reports its mode to the bottom line (`keys.showFieldMode`): NORMAL, VISUAL, V-LINE,
  V-BLOCK, REPLACE; null (the engine's INSERT) while typing.
- Its look is `editor.css` (a file, so it holds under the desktop app's `style-src 'self'`).
  CodeMirror writes its own base styles (and Vim's block cursor) as the text of a `<style>`
  element, which that policy makes the browser ignore; `styles.ts` then copies the rules
  into a constructed style sheet (the policy does not govern the CSSOM). The policy is not
  loosened. Where the element is not blocked nothing is copied.
- The keys are listed in the help as "Prompt editor" (`EDITOR_KEYS`); the box's own keys
  are the caller's map.

Tests reach the text through `boxText(el)`, `setBoxCaret(el, at)`, `boxPlaceholder(el)` and
`boxDisabled(el)` from `common/editor/testing.ts`, which work on the text area and the editor
alike; find the box by its label. `src/test/setup.ts` gives jsdom's ranges empty boxes for
CodeMirror. jsdom has no layout: the block cursor, the styles and scrolling are proved by the
browser walks in `clients/desktop/e2e`.

### What the engine binds, and what it leaves to the views

The engine binds `:` `f` `?` `g?` `h` `l` `<C-w>h` `<C-w>l` `<C-w>w` `<C-w>p` `i` `gi` `gu`
`g,` `<C-o>` `<C-i>` `K` and the list keys, and the commands `:settings [page]`,
`:theme [light|dark|system]`, `:keys`, `:help` and `:usage` (no arguments). These keys of
docs/keyboard.md 3.1 are **not** the engine's; they come with the views, through the
interface above:

| Keys                                                                            | Package    |
| ------------------------------------------------------------------------------- | ---------- |
| `gs`, `]s` `[s`, `<C-^>`, `gn`                                                  | K2         |
| `gr`, `gt` `gT`, `<C-c>` (decline when text is selected, so the browser copies) | K3         |
| every key and command of sections 3.3 to 3.9 and 3.10 other than the engine's   | K2, K3, K4 |

`K` shows, in the bottom line, the text of the focused element's tooltip (`Tooltip`,
`aria-describedby` to a `role="tooltip"`) or its `title`, else those of up to three
elements inside it.

### Testing keys

The hooks do nothing outside `App` (a component rendered alone keeps working). Test keys
through the rendered app (`renderApp` from `src/test/render`), with `userEvent`: focus
starts on the page, `j` enters the main area's first pane. In `user.keyboard`, write `[` as
`[[` and `{` as `{{`; Ctrl keys as `{Control>}d{/Control}`. `src/keys/test-app.tsx` is a
worked example of a feature that marks panes, binds keys and commands, fills the slot and
supplies a row model. Each test starts with the keys on (empty storage).

## Sidebar, sessions and projects

The sidebar is on the right of the main area, or on the left: `LayoutStore` (`app/layout.ts`,
`useApp().layout`), kept under `agentcode.web.sidebar.side` when it is not the default, set
in Settings > Appearance and with `:sidebar left|right`. The frame draws the sidebar and the
main area in the order they are seen (the main area is not started again when the side
changes), so the tab order and the engine's `h` and `l`, which go by the document's order,
follow the eye. The phone's drawer opens from the same side; the key towards it opens it
(`l` on the right, `h` on the left) and the key towards the main area closes it.

The sidebar keeps Projects, Chats, Usage and Settings in that order. Each
section expands below its heading. Two sections can stay open and scroll
independently. Opening a third closes the oldest. The Projects bar keeps
**New session** and **Add project** side by side even when the list is
collapsed. In a narrow sidebar, use the plus for a session and the folder
with a plus for a project.

The sidebar (`src/app/sidebar`) lists the projects in the server's order (`position`, then
name; `ServerView.projects` is kept in it) with their sessions, newest first. A project
there is a repository (`projectGroups` from `@agentcode/client`): checkouts with the same
`remote.key`, on this computer or others, are one bar (`section[data-project-section]`
holds the primary checkout's id), with the sessions of all of them; a session on another
computer names it after its agent (`useOtherComputer`, `data-testid="session-computer"`:
"Codex on laptop"), in the bar and in a project page's list. An open session's line under
the tabs ends with its computer once the server has machines, and a project's page lists
each checkout with its computer and directory (`ProjectWhere`,
`data-testid="project-where"`). A
project without a remote is a bar of its own, so against a server without machines nothing
changes. A session whose computer is not connected (`sessionReachable`) is dimmed (its link
has `data-unreachable`); opened, it says so in one line (`data-testid="session-unreachable"`)
instead of loading, and above what it last showed, until the computer is back. The bar opens
the primary checkout's page and is marked while a checkout's page or a session of any
checkout shows; moving a bar (`project/reorder` with `reorderGroupsParams`) moves every
checkout, and "Archive project" archives every checkout. A project's
heading is a bar (`data-testid="project-heading"`): a click anywhere on it that is not on the
fold button, the name's link or the menu opens the project's page, and the bar is marked
(with `aria-current="page"` on the name's link, which is where the keys' cursor then enters
the sidebar) while that page or the project's settings show. Archived
projects are left out with their sessions, here, in the new-session dialog and wherever a
project is offered; Settings > Projects lists them in a section of their own with
"Unarchive", and a project's pages say it is archived, with "Unarchive".

- **Session dots.** Green means running, amber means waiting for an answer, blue means
  finished with an unread result, and gray means nothing new. Red signals an error.
  The app remembers sessions it sees running or waiting under
  `agentcode.web.pending.<server id>`. A result counts as read when its conversation
  is loaded in a visible, focused window. Existing idle sessions start gray.
- **Recent sessions.** The sidebar and project page show the five most recently updated
  sessions per project by default. Choose "Show all" to see older ones. The session
  switcher starts with the latest five across projects. Both searches include older
  unarchived sessions. On startup and during maintenance, the server archives sessions
  last updated more than 14 days ago unless they are running or waiting for an answer.
  Choose "Unarchive" in project settings to bring a session back.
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
- **Adding a project** ("Add project" in the sidebar, the start page, and the new-session
  dialog's form; `new-project.tsx`). Where the server says `projects.create`, one field
  takes a name (`project/create {name, repository}`), something `git clone` takes
  (`https://`, `ssh://`, `git@host:path`, `file://`: `project/create {url}`) or a path
  (`/`, `~`: `project/add {root}`, with directory suggestions), told apart by
  `readProjectInput` (`project-input.ts`). Under the field, where the chosen computer's
  capabilities say `projects.github` and the field is not a path or a URL, is a "Create
  GitHub repository" checkbox: off until checked, then as it was last left
  (`create-repo.ts`, local storage). Checking it shows "Repository owner". The selected
  computer's `gh` supplies the signed-in account (the default) and organizations where it
  can create repositories. Selecting an organization sends `github_owner` separately from
  the folder name. Changing computers reloads the owners. If the lookup fails, the user
  can retry or continue with the signed-in account.
  "Options", closed at first, has the computer (this one
  and the connected others; shown only when there are others), for a new project the
  repository's visibility (private or public) when the box is checked or else the
  repository (local git or none), and the directory (empty: the computer's default). The chosen computer's `machine_id` goes on the call and on `project/browse`.
  `project/create` runs without a time limit; the button says "Creating…" or "Cloning…",
  and the dialog can be closed meanwhile. A failure shows the server's message and
  `data.detail`. Elsewhere the dialog is the path and name of before.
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

## Workflows

Open **Workflows** from the main menu in the top bar (`#/workflows`). The editor starts with the server
defaults. To edit existing rules, choose **Import TOML** and open a local TOML file
or paste the workflow sections from the server user's config. Import replaces the
draft. Only workflow settings are kept, so unrelated config and comments never
appear in the export.

Choose **Archive when** to set the built-in push policy. **Add hook** creates an
independent flow. Select the event, condition and command cards to edit each step.
Any selected event can trigger the hook, and all conditions must match. Enter each
argument separately, including arguments with spaces.

Drafts are kept per saved server in this tab's session storage. The editor makes no
server calls and never runs commands. Use **Export TOML** to review, copy or download
the workflow sections. Replace only those sections in the server user's
`~/.config/agentcode/config.toml` (or `$XDG_CONFIG_HOME/agentcode/config.toml`) and
restart the server. See [Session workflows](../../crates/ac-server/WORKFLOWS.md) for
event data, command privileges and delivery limits.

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

In Normal mode, press `]` then `m` for the next saved server, or `[` then `m` for
the previous one. Both wrap around in the order of Settings > Connection. Switching back
opens the last session you viewed on that computer. Opening the app again also resumes
that session.
An explicit link opens its own destination.

The title bar has no server switcher: which server the window talks to is Settings >
Connection (`:connect`), where the current server's row says how its connection is doing
(`data-testid="connection-state"`: muted green connected, cycling colours connecting, red
failed; with reduced motion, connecting is a steady accent colour). The frame's root
carries the state as `data-connection` for the browser walks. While disconnected, a banner
above the main area shows the reason, the countdown to the next attempt, and Retry. It
offers Change token when the server refuses the token.

Settings > Computers (`app/settings/computers.tsx`, `:computers`) lists the other computers
the server keeps a connection to (`ServerView.machines`): name, host, status (connected,
connecting, or not connected with its `detail`), "Try again" (`machine/connect`) for one
that is not connected, Remove (`machine/remove`, asked first) and adding one by its SSH host
(`machine/add`), with the name and the program's path behind "More". Adding and removing
need the `admin` scope. A server without `capabilities.machines` does not list the page,
and its address says it is not available.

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
needs no token it asks for none; the Connection page and the connection banner offer no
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

Without them nothing changes: links open in a new tab, and the Connection page and server
dialog say tokens are kept in this browser's local storage (`DEFAULT_WORDING`).

## Tests

Vitest with Testing Library in jsdom. Every test runs on the in-memory transport; there
is no network and no browser. `src/test/scenario-server.ts` plays a recorded scenario
from `fixtures/` to the whole app and checks each call (params included) against the
recording; `src/test/fake-server.ts` scripts a server by hand.

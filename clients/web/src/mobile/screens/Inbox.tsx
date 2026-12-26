import type { ServerView } from "@agentcode/client";
import type { SessionId } from "@agentcode/protocol";
import { useId, useMemo, useRef, useState } from "react";
import { byRecentActivity } from "../../app/session/recent";
import { RelativeTime } from "../../common/components/RelativeTime";
import { statusLabel } from "../../common/components/StatusBadge";
import { Icon } from "../../common/icons/icons";
import { QUESTIONS } from "../../common/questions";
import "./inbox.css";

interface InboxProps {
  readonly onNew?: (() => void) | undefined;
  readonly view: ServerView;
  readonly onOpen: (id: SessionId) => void;
}

const FILTERS = [
  { value: "all", label: "All chats" },
  { value: "waiting", label: "Waiting" },
  { value: "running", label: "Running" },
] as const;

type Filter = (typeof FILTERS)[number]["value"];

export function Inbox({ view, onOpen, onNew }: InboxProps) {
  const headingId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");

  const chats = useMemo(() => {
    const projects = new Map(view.projects.map((project) => [project.id, project]));
    const agents = new Map(view.agents.map((agent) => [agent.id, agent.name]));
    return view.sessions
      .filter((session) => !session.archived && !projects.get(session.project_id)?.archived)
      .sort(byRecentActivity)
      .map((session) => {
        const project = projects.get(session.project_id);
        const name =
          session.project_id === QUESTIONS ? "General chat" : (project?.name ?? "Project");
        const title = session.title?.trim() || "Untitled chat";
        const branch = session.workspace.mode === "worktree" ? session.workspace.branch : "";
        const searchable = [
          title,
          name,
          branch,
          project?.root ?? session.workspace.path,
          agents.get(session.agent_id) ?? session.agent_id,
        ]
          .join(" ")
          .toLowerCase();
        return { session, title, name, branch, searchable };
      });
  }, [view.agents, view.projects, view.sessions]);

  const search = query.trim().toLowerCase();
  const terms = search ? search.split(/\s+/) : [];
  const filtered = Boolean(search) || filter !== "all";
  const results = chats.filter(
    ({ session, searchable }) =>
      (filter === "all" || session.status === filter) &&
      terms.every((term) => searchable.includes(term)),
  );
  const loading = results.length === 0 && view.sync !== "synced";

  return (
    <section className="mobile-inbox" aria-labelledby={headingId}>
      <div className="mobile-inbox-layout">
        <div className="mobile-inbox-heading">
          <h1 id={headingId}>Chats</h1>
          {onNew && (
            <button type="button" onClick={onNew}>
              <Icon name="plus" size={18} />
              New session
            </button>
          )}
        </div>
        <search className="mobile-inbox-search">
          <Icon name="search" size={19} />
          <input
            ref={searchInput}
            type="search"
            aria-label="Search chats"
            placeholder="Search chats"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            autoComplete="off"
            enterKeyHint="search"
            spellCheck={false}
          />
          {query ? (
            <button
              type="button"
              aria-label="Clear search"
              onClick={() => {
                setQuery("");
                searchInput.current?.focus();
              }}
            >
              <Icon name="close" size={18} />
            </button>
          ) : null}
        </search>
        <fieldset className="mobile-inbox-filters" aria-label="Filter chats">
          {FILTERS.map(({ value, label }) => (
            <button
              key={value}
              type="button"
              aria-pressed={filter === value}
              onClick={() => setFilter(value)}
            >
              {label}
            </button>
          ))}
        </fieldset>

        {loading ? (
          <p className="mobile-inbox-loading" role="status">
            <span className="mobile-inbox-spinner" aria-hidden="true" />
            Loading chats…
          </p>
        ) : results.length ? (
          <>
            {filtered ? (
              <p className="mobile-inbox-list-heading" role="status">
                {results.length === 1 ? "1 chat" : `${results.length} chats`}
              </p>
            ) : (
              <h2 className="mobile-inbox-list-heading">Recent</h2>
            )}
            <ul
              className="mobile-inbox-list"
              aria-label={filtered ? "Matching chats" : "Recent chats"}
            >
              {results.map(({ session, title, name, branch }) => (
                <li key={session.id}>
                  <button
                    type="button"
                    className="mobile-inbox-row"
                    data-status={session.status}
                    onClick={() => onOpen(session.id)}
                  >
                    <span className="mobile-inbox-row-icon">
                      <Icon name="chat" size={20} />
                    </span>
                    <span className="mobile-inbox-row-copy">
                      <span className="mobile-inbox-chat-title" dir="auto">
                        {title}
                      </span>
                      <span className="mobile-inbox-project">
                        <Icon name="folder" size={13} />
                        <span>{name}</span>
                        {branch ? (
                          <span className="mobile-inbox-branch" title={branch}>
                            {branch}
                          </span>
                        ) : null}
                      </span>
                      <span className="mobile-inbox-meta">
                        <span className="mobile-inbox-status">{statusLabel(session.status)}</span>
                        <RelativeTime ts={session.updated_at ?? session.created_at} />
                      </span>
                    </span>
                    <Icon className="mobile-inbox-chevron" name="chevronRight" size={18} />
                  </button>
                </li>
              ))}
            </ul>
          </>
        ) : (
          <div className="mobile-inbox-empty">
            <span className="mobile-inbox-empty-icon">
              <Icon name={filtered ? "search" : "chat"} size={25} />
            </span>
            <div role="status">
              <h2>{filtered ? "No matching chats" : "No chats yet"}</h2>
              <p>
                {filtered
                  ? "Try another search or filter."
                  : "Chats you start on the connected server will appear here."}
              </p>
            </div>
            {filtered ? (
              <button
                type="button"
                onClick={() => {
                  setFilter("all");
                  setQuery("");
                  searchInput.current?.focus();
                }}
              >
                Clear filters
              </button>
            ) : null}
          </div>
        )}
      </div>
    </section>
  );
}

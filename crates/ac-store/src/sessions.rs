//! Projects and sessions: lookups, listing, project writes and session
//! deletion. Session rows are written through [`crate::SessionBatch`].

use ac_protocol::driver::ResumeToken;
use ac_protocol::methods::session::{SessionListParams, SessionListResult};
use ac_protocol::model::{Project, Session, SessionSummary};
use ac_protocol::{ProjectId, SessionId};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::codec::{decode_cursor, encode_cursor, limit, ms};
use crate::error::{Error, Result};
use crate::handle::Store;
use crate::rows::{self, SUMMARY_COLS, project_from_row, summary_from_row, unique_to_conflict};
use crate::settings::USAGE_KEEP_AFTER_DELETE;

const PROJECT_COLS: &str = "id, root, name, git, created_ms, trusted, archived, position";

impl Store {
    // ------------------------------------------------------------ projects

    /// Adds a project. [`Error::Conflict`] when its id or root is taken.
    ///
    /// The project is stored untrusted whatever its `trusted` field says:
    /// only [`Store::set_project_trusted`] grants trust, so a project removed
    /// and added again at the same root starts untrusted. Likewise it is
    /// stored unarchived and without a position whatever `archived` and
    /// `position` say (see [`Store::set_project_archived`] and
    /// [`Store::set_project_positions`]). `local_config` is not stored.
    pub async fn insert_project(&self, project: Project) -> Result<()> {
        self.write(move |c| {
            c.execute(
                "INSERT INTO project (id, root, name, git, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    project.id.as_str(),
                    project.root,
                    project.name,
                    project.git,
                    ms(project.created_at)
                ],
            )
            .map_err(|e| {
                unique_to_conflict(e, || {
                    format!("project root `{}` already added", project.root)
                })
            })?;
            Ok(())
        })
        .await
    }

    /// Replaces a project's root, name and git flag. Its trusted flag,
    /// archived flag and position are left as they are (see
    /// [`Store::set_project_trusted`], [`Store::set_project_archived`] and
    /// [`Store::set_project_positions`]); `local_config` is not stored.
    pub async fn update_project(&self, project: Project) -> Result<()> {
        self.write(move |c| {
            let n = c
                .execute(
                    "UPDATE project SET root = ?2, name = ?3, git = ?4 WHERE id = ?1",
                    params![project.id.as_str(), project.root, project.name, project.git],
                )
                .map_err(|e| {
                    unique_to_conflict(e, || {
                        format!("project root `{}` already added", project.root)
                    })
                })?;
            if n == 0 {
                return Err(Error::not_found("project", &project.id));
            }
            Ok(())
        })
        .await
    }

    /// Sets a project's trusted flag and returns the updated project.
    /// [`Error::NotFound`] when it does not exist. Setting the value it
    /// already has succeeds and changes nothing. The returned project's
    /// `local_config` is `false`: it is not stored.
    pub async fn set_project_trusted(
        &self,
        project_id: ProjectId,
        trusted: bool,
    ) -> Result<Project> {
        self.write(move |c| {
            let n = c.execute(
                "UPDATE project SET trusted = ?2 WHERE id = ?1",
                params![project_id.as_str(), trusted],
            )?;
            if n == 0 {
                return Err(Error::not_found("project", &project_id));
            }
            load_project(c, &project_id)
        })
        .await
    }

    /// Sets a project's archived flag and returns the updated project.
    /// [`Error::NotFound`] when it does not exist. Setting the value it
    /// already has succeeds and changes nothing. Its position is kept. The
    /// returned project's `local_config` is `false`: it is not stored.
    pub async fn set_project_archived(
        &self,
        project_id: ProjectId,
        archived: bool,
    ) -> Result<Project> {
        self.write(move |c| {
            let n = c.execute(
                "UPDATE project SET archived = ?2 WHERE id = ?1",
                params![project_id.as_str(), archived],
            )?;
            if n == 0 {
                return Err(Error::not_found("project", &project_id));
            }
            load_project(c, &project_id)
        })
        .await
    }

    /// Sets the positions of several projects in one transaction and
    /// returns every project, as [`Store::projects`] does. Projects not
    /// listed keep theirs. [`Error::NotFound`] when any listed project does
    /// not exist, and then nothing changes. Working out the order
    /// (`project/reorder`) is the caller's.
    pub async fn set_project_positions(
        &self,
        positions: Vec<(ProjectId, u32)>,
    ) -> Result<Vec<Project>> {
        self.write(move |c| {
            let mut st = c.prepare_cached("UPDATE project SET position = ?2 WHERE id = ?1")?;
            for (project_id, position) in &positions {
                if st.execute(params![project_id.as_str(), position])? == 0 {
                    return Err(Error::not_found("project", project_id));
                }
            }
            drop(st);
            all_projects(c)
        })
        .await
    }

    /// Removes a project and returns it (`None` if it did not exist).
    /// [`Error::ProjectInUse`] while any session refers to it: delete those
    /// first.
    pub async fn remove_project(&self, project_id: ProjectId) -> Result<Option<Project>> {
        self.write(move |c| {
            let sql = format!("SELECT {PROJECT_COLS} FROM project WHERE id = ?1");
            let mut st = c.prepare(&sql)?;
            let mut rows = st.query([project_id.as_str()])?;
            let Some(r) = rows.next()? else {
                return Ok(None);
            };
            let project = project_from_row(r)?;
            let in_use: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM session WHERE project_id = ?1)",
                [project_id.as_str()],
                |r| r.get(0),
            )?;
            if in_use {
                return Err(Error::ProjectInUse(project_id.to_string()));
            }
            c.execute("DELETE FROM project WHERE id = ?1", [project_id.as_str()])?;
            Ok(Some(project))
        })
        .await
    }

    /// One project.
    pub async fn project(&self, project_id: ProjectId) -> Result<Option<Project>> {
        self.read(move |c| {
            let sql = format!("SELECT {PROJECT_COLS} FROM project WHERE id = ?1");
            let mut st = c.prepare_cached(&sql)?;
            let mut rows = st.query([project_id.as_str()])?;
            rows.next()?.map(project_from_row).transpose()
        })
        .await
    }

    /// The project with this root directory, if any.
    pub async fn project_by_root(&self, root: String) -> Result<Option<Project>> {
        self.read(move |c| {
            let sql = format!("SELECT {PROJECT_COLS} FROM project WHERE root = ?1");
            let mut st = c.prepare_cached(&sql)?;
            let mut rows = st.query([root])?;
            rows.next()?.map(project_from_row).transpose()
        })
        .await
    }

    /// Every project, archived ones included, oldest first (ordering by
    /// position and name is the caller's).
    pub async fn projects(&self) -> Result<Vec<Project>> {
        self.read(|c| all_projects(c)).await
    }

    // ------------------------------------------------------------ sessions

    /// One session, without its items.
    pub async fn session(&self, session_id: SessionId) -> Result<Option<Session>> {
        self.read(move |c| rows::load_session(c, &session_id)).await
    }

    /// The driver's resume token for a session, if one was stored.
    pub async fn resume_token(&self, session_id: SessionId) -> Result<Option<ResumeToken>> {
        self.read(move |c| {
            let row: Option<Option<String>> = c
                .prepare_cached("SELECT resume_token FROM session WHERE id = ?1")?
                .query_row([session_id.as_str()], |r| r.get(0))
                .optional()?;
            match row {
                None => Err(Error::not_found("session", &session_id)),
                Some(t) => Ok(t.map(ResumeToken)),
            }
        })
        .await
    }

    /// `session/list`: newest activity first (`updated_at` descending, then
    /// id), filtered by project, statuses and the archived flag. Default page
    /// size 50, at most 500. [`Error::InvalidCursor`] for a cursor this store
    /// did not produce.
    pub async fn list_sessions(&self, params: SessionListParams) -> Result<SessionListResult> {
        self.read(move |c| {
            let mut conds: Vec<String> = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if let Some(p) = &params.project_id {
                args.push(SqlValue::Text(p.to_string()));
                conds.push(format!("project_id = ?{}", args.len()));
            }
            if !params.include_archived {
                conds.push("archived = 0".into());
            }
            if let Some(statuses) = &params.status {
                if statuses.is_empty() {
                    return Ok(SessionListResult {
                        items: Vec::new(),
                        next_cursor: None,
                    });
                }
                let mut marks = Vec::new();
                for s in statuses {
                    args.push(SqlValue::Text(s.as_str().to_owned()));
                    marks.push(format!("?{}", args.len()));
                }
                conds.push(format!("status IN ({})", marks.join(", ")));
            }
            if let Some(cur) = &params.cursor {
                let (ms, id) = decode_cursor(cur)?;
                args.push(SqlValue::Integer(ms));
                args.push(SqlValue::Text(id));
                let (a, b) = (args.len() - 1, args.len());
                conds.push(format!(
                    "(updated_ms < ?{a} OR (updated_ms = ?{a} AND id < ?{b}))"
                ));
            }
            let lim = limit(params.limit, 50, 500);
            args.push(SqlValue::Integer(lim + 1));
            let filter = if conds.is_empty() {
                String::new()
            } else {
                format!("WHERE {}", conds.join(" AND "))
            };
            let sql = format!(
                "SELECT {SUMMARY_COLS} FROM session {filter} \
                 ORDER BY updated_ms DESC, id DESC LIMIT ?{}",
                args.len()
            );
            let mut st = c.prepare(&sql)?;
            let mut rows = st.query(params_from_iter(args))?;
            let mut items: Vec<SessionSummary> = Vec::new();
            let mut more = false;
            while let Some(r) = rows.next()? {
                if i64::try_from(items.len()).unwrap_or(i64::MAX) == lim {
                    more = true;
                    break;
                }
                items.push(summary_from_row(r)?);
            }
            let next_cursor = if more {
                items
                    .last()
                    .map(|s| encode_cursor(s.updated_at.unix_millis(), s.id.as_str()))
            } else {
                None
            };
            Ok(SessionListResult { items, next_cursor })
        })
        .await
    }

    /// Deletes a session with its turns, items, requests and events, and its
    /// usage rows unless the `usage.keep_after_delete` setting is `true`.
    /// Returns the session's summary as it was (for `session.deleted`), or
    /// `None` when it did not exist. One transaction.
    pub async fn delete_session(&self, session_id: SessionId) -> Result<Option<SessionSummary>> {
        self.write(move |c| {
            let Some(session) = rows::load_session(c, &session_id)? else {
                return Ok(None);
            };
            let keep = crate::settings::get_setting(c, &USAGE_KEEP_AFTER_DELETE)?.unwrap_or(false);
            if !keep {
                c.execute(
                    "DELETE FROM usage_turn WHERE session_id = ?1",
                    [session_id.as_str()],
                )?;
            }
            // Turns, items, requests and events cascade.
            c.execute("DELETE FROM session WHERE id = ?1", [session_id.as_str()])?;
            Ok(Some(SessionSummary::from(&session)))
        })
        .await
    }
}

/// One project, inside a transaction. [`Error::NotFound`] when absent.
fn load_project(c: &Connection, project_id: &ProjectId) -> Result<Project> {
    let sql = format!("SELECT {PROJECT_COLS} FROM project WHERE id = ?1");
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query([project_id.as_str()])?;
    match rows.next()? {
        Some(r) => project_from_row(r),
        None => Err(Error::not_found("project", project_id)),
    }
}

/// Every project, oldest first, inside a transaction.
fn all_projects(c: &Connection) -> Result<Vec<Project>> {
    let sql = format!("SELECT {PROJECT_COLS} FROM project ORDER BY created_ms, id");
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(project_from_row(r)?);
    }
    Ok(out)
}

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub command: String,
}

pub fn list(db: &Db) -> Result<Vec<Snippet>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(
        "SELECT id, title, command FROM snippets WHERE deleted_at IS NULL
         ORDER BY title COLLATE NOCASE",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Snippet { id: r.get(0)?, title: r.get(1)?, command: r.get(2)? })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn save(db: &Db, mut snippet: Snippet) -> Result<Snippet> {
    if snippet.command.trim().is_empty() {
        return Err(Error::Invalid("enter a command".into()));
    }
    if snippet.title.trim().is_empty() {
        snippet.title = snippet.command.lines().next().unwrap_or_default().chars().take(60).collect();
    }
    if snippet.id.is_empty() {
        snippet.id = uuid::Uuid::new_v4().to_string();
    }
    db.conn().execute(
        "INSERT INTO snippets (id, title, command, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET title = excluded.title, command = excluded.command,
            updated_at = excluded.updated_at, deleted_at = NULL",
        params![snippet.id, snippet.title, snippet.command, now_ms()],
    )?;
    Ok(snippet)
}

pub fn delete(db: &Db, id: &str) -> Result<()> {
    db.conn().execute(
        "UPDATE snippets SET deleted_at = ?2, updated_at = ?2, command = '' WHERE id = ?1",
        params![id, now_ms()],
    )?;
    Ok(())
}

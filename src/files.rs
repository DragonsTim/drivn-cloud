//! Storage, files API, uploads, downloads, trash, search and thumbnails (#5-#9, #12).
//!
//! Metadata lives in SQLite; contents are stored by file id under `data/files/<id>`.
//! Because paths on disk never come from user input, path traversal is impossible by design.

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use futures_util::StreamExt;
use serde::{Deserialize, Deserializer, Serialize};
use sqlx::{Sqlite, SqlitePool, Transaction};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::{
    AppState, Config,
    auth::User,
    error::{AppError, Result, bad},
    now, random_token,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/files", get(list))
        .route("/api/files/{id}", get(info).patch(update).delete(trash))
        .route("/api/files/{id}/content", get(content))
        .route(
            "/api/files/{id}/thumbnail",
            get(thumbnail).put(put_thumbnail),
        )
        .route("/api/folders", post(create_folder))
        .route("/api/documents", post(create_document))
        .route("/api/trash", get(list_trash).delete(empty_trash))
        .route("/api/trash/{id}", delete(purge))
        .route("/api/trash/{id}/restore", post(restore))
        .route("/api/search", get(search))
        .route("/api/uploads", post(start_upload))
        .route(
            "/api/uploads/{id}",
            get(upload_status).patch(upload_chunk).delete(cancel_upload),
        )
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Entry {
    pub id: i64,
    pub owner_id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub mime: String,
    pub created_at: i64,
    pub modified_at: i64,
    /// Location on disk for items inside a server folder (never sent to clients).
    #[serde(skip)]
    pub disk_path: Option<String>,
    /// This folder is a server folder (DRIVN_MOUNTS) itself.
    pub mount: bool,
    /// Inside a read-only server folder.
    #[serde(skip)]
    pub read_only: bool,
}

pub fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
    {
        return Err(bad("invalid name"));
    }
    Ok(name)
}

/// A non-trashed item owned by `user`.
pub async fn get_owned(db: &SqlitePool, user: &User, id: i64) -> Result<Entry> {
    sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE id = ? AND owner_id = ? AND trashed_at IS NULL"
    ))
    .bind(id)
    .bind(user.id)
    .fetch_optional(db)
    .await?
    .ok_or(AppError::NotFound)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    View,
    Edit,
    Owner,
}

pub struct Item {
    pub entry: Entry,
    pub access: Access,
    /// The item itself was shared with the user (as opposed to a folder above it).
    pub share_root: bool,
}

/// A non-trashed item and what `user` may do with it: own it, or have it (or a folder above it)
/// shared with them. NotFound if they have no access at all.
pub async fn get_access(db: &SqlitePool, user: &User, id: i64) -> Result<Item> {
    let entry: Entry = sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE id = ? AND trashed_at IS NULL"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(AppError::NotFound)?;
    // Read-only server folders cap everyone, including the owner, at viewing.
    let cap = |a: Access| {
        if entry.read_only {
            a.min(Access::View)
        } else {
            a
        }
    };
    if entry.owner_id == user.id {
        let access = cap(Access::Owner);
        return Ok(Item {
            entry,
            access,
            share_root: false,
        });
    }
    let (can_edit, share_root): (Option<i64>, Option<i64>) = sqlx::query_as(
        "WITH RECURSIVE anc(id, parent_id, depth) AS (
            SELECT id, parent_id, 0 FROM files WHERE id = ?1
            UNION ALL SELECT f.id, f.parent_id, anc.depth + 1 FROM files f JOIN anc ON f.id = anc.parent_id)
         SELECT MAX(us.can_edit), MAX(anc.depth = 0)
         FROM user_shares us JOIN anc ON us.file_id = anc.id WHERE us.user_id = ?2",
    )
    .bind(id)
    .bind(user.id)
    .fetch_one(db)
    .await?;
    let access = cap(match can_edit {
        None => return Err(AppError::NotFound),
        Some(1) => Access::Edit,
        Some(_) => Access::View,
    });
    Ok(Item {
        entry,
        access,
        share_root: share_root == Some(1),
    })
}

/// A non-trashed item `user` owns, or that is (inside) something shared with them.
pub async fn get_readable(db: &SqlitePool, user: &User, id: i64) -> Result<Entry> {
    Ok(get_access(db, user, id).await?.entry)
}

/// An item `user` may rename, move or trash: their own, or inside a folder shared with them
/// for editing (but not the shared item itself).
pub async fn get_modifiable(db: &SqlitePool, user: &User, id: i64) -> Result<Entry> {
    let item = get_access(db, user, id).await?;
    if item.entry.mount {
        return Err(bad(
            "server folders are configured with DRIVN_MOUNTS and can't be changed here",
        ));
    }
    match item.access {
        Access::Owner => Ok(item.entry),
        Access::Edit if !item.share_root => Ok(item.entry),
        _ => Err(AppError::Forbidden),
    }
}

/// True if `id` is `ancestor` or lies somewhere below it.
pub async fn is_within(db: &SqlitePool, id: i64, ancestor: i64) -> Result<bool> {
    let (found,): (bool,) = sqlx::query_as(
        "WITH RECURSIVE anc(id, parent_id) AS (
            SELECT id, parent_id FROM files WHERE id = ?1
            UNION ALL SELECT f.id, f.parent_id FROM files f JOIN anc ON f.id = anc.parent_id)
         SELECT EXISTS (SELECT 1 FROM anc WHERE id = ?2)",
    )
    .bind(id)
    .bind(ancestor)
    .fetch_one(db)
    .await?;
    Ok(found)
}

pub async fn entry_by_id(db: &SqlitePool, id: i64) -> Result<Entry> {
    sqlx::query_as(concat!("SELECT ", cols!(), " FROM files WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound)
}

/// Disk folder of `parent` if it is (inside) a server folder.
async fn disk_dir(db: &SqlitePool, parent: Option<i64>) -> Result<Option<std::path::PathBuf>> {
    Ok(match parent {
        Some(pid) => entry_by_id(db, pid).await?.disk_path.map(Into::into),
        None => None,
    })
}

/// Folder `user` may add items to; None = their drive root. Returns (owner of new items, folder).
pub async fn writable_folder(
    db: &SqlitePool,
    user: &User,
    parent: Option<i64>,
) -> Result<(i64, Option<i64>)> {
    let Some(pid) = parent else {
        return Ok((user.id, None));
    };
    let item = get_access(db, user, pid).await?;
    if !item.entry.is_dir {
        return Err(bad("target is not a folder"));
    }
    if item.access < Access::Edit {
        return Err(AppError::Forbidden);
    }
    Ok((item.entry.owner_id, Some(pid)))
}

/// `name`, or `name (1).ext`, `name (2).ext`, ... — the first one not taken in the folder.
/// "report.pdf", 2 -> "report (2).pdf"
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    format!("{stem} ({n}){ext}")
}

pub async fn unique_name(
    tx: &mut Transaction<'_, Sqlite>,
    owner: i64,
    parent: Option<i64>,
    name: &str,
) -> Result<String> {
    for n in 0..1000 {
        let candidate = if n == 0 {
            name.to_string()
        } else {
            numbered(name, n)
        };
        let (taken,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM files WHERE owner_id = ? AND ifnull(parent_id, 0) = ifnull(?, 0)
             AND name = ? COLLATE NOCASE AND trashed_at IS NULL)",
        )
        .bind(owner)
        .bind(parent)
        .bind(&candidate)
        .fetch_one(&mut **tx)
        .await?;
        if !taken {
            return Ok(candidate);
        }
    }
    Err(AppError::Conflict("too many items with this name".into()))
}

pub async fn remove_blob(cfg: &Config, file_id: i64) {
    let _ = tokio::fs::remove_file(cfg.blob_path(file_id)).await;
    let _ = tokio::fs::remove_file(cfg.thumb_path(file_id)).await;
}

#[derive(Deserialize)]
struct ListQuery {
    parent: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    user: User,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<Entry>>> {
    let rows = match q.parent {
        Some(pid) => {
            let dir = get_readable(&state.db, &user, pid).await?;
            if !dir.is_dir {
                return Err(bad("not a folder"));
            }
            // Pick up changes made directly on the server.
            crate::mounts::sync_dir(&state, &dir).await?;
            sqlx::query_as(concat!(
                "SELECT ",
                cols!(),
                " FROM files WHERE parent_id = ? AND trashed_at IS NULL"
            ))
            .bind(pid)
            .fetch_all(&state.db)
            .await?
        }
        None => {
            sqlx::query_as(concat!(
                "SELECT ",
                cols!(),
                " FROM files WHERE owner_id = ? AND parent_id IS NULL AND trashed_at IS NULL"
            ))
            .bind(user.id)
            .fetch_all(&state.db)
            .await?
        }
    };
    Ok(Json(rows))
}

#[derive(Serialize, sqlx::FromRow)]
struct Crumb {
    id: i64,
    name: String,
    #[serde(skip)]
    shared: bool,
}

#[derive(Serialize)]
struct Info {
    #[serde(flatten)]
    entry: Entry,
    /// Ancestors from the top down, excluding the item itself.
    path: Vec<Crumb>,
    owned: bool,
    access: Access,
}

async fn info(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
) -> Result<Json<Info>> {
    let Item { entry, access, .. } = get_access(&state.db, &user, id).await?;
    let mut path: Vec<Crumb> = sqlx::query_as(
        "WITH RECURSIVE anc(id, parent_id, depth) AS (
            SELECT id, parent_id, 0 FROM files WHERE id = ?1
            UNION ALL SELECT f.id, f.parent_id, anc.depth + 1 FROM files f JOIN anc ON f.id = anc.parent_id)
         SELECT f.id, f.name, EXISTS (SELECT 1 FROM user_shares us WHERE us.file_id = f.id AND us.user_id = ?2) AS shared
         FROM anc JOIN files f ON f.id = anc.id WHERE anc.depth > 0 ORDER BY anc.depth DESC",
    )
    .bind(id)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let owned = entry.owner_id == user.id;
    if !owned {
        // Don't reveal folders above what was shared: keep from the topmost shared ancestor down,
        // or nothing if the item itself is the shared one.
        match path.iter().position(|c| c.shared) {
            Some(i) => {
                path.drain(..i);
            }
            None => path.clear(),
        }
    }
    Ok(Json(Info {
        entry,
        path,
        owned,
        access,
    }))
}

#[derive(Deserialize)]
struct NewFolder {
    parent_id: Option<i64>,
    name: String,
}

async fn create_folder(
    State(state): State<AppState>,
    user: User,
    Json(body): Json<NewFolder>,
) -> Result<Json<Entry>> {
    let name = validate_name(&body.name)?;
    let (owner, parent) = writable_folder(&state.db, &user, body.parent_id).await?;
    let disk = disk_dir(&state.db, parent).await?.map(|d| d.join(name));
    let mut tx = state.db.begin().await?;
    let entry = sqlx::query_as(concat!(
        "INSERT INTO files (owner_id, parent_id, name, is_dir, disk_path) VALUES (?, ?, ?, 1, ?) RETURNING ",
        cols!()
    ))
    .bind(owner)
    .bind(parent)
    .bind(name)
    .bind(disk.as_ref().map(|d| d.to_string_lossy().into_owned()))
    .fetch_one(&mut *tx)
    .await?;
    if let Some(d) = &disk {
        if tokio::fs::symlink_metadata(d).await.is_ok() {
            return Err(AppError::Conflict(
                "an item with this name already exists on the server".into(),
            ));
        }
        tokio::fs::create_dir(d).await?;
    }
    tx.commit().await?;
    Ok(Json(entry))
}

#[derive(Deserialize)]
struct NewDocument {
    parent_id: Option<i64>,
    /// "document", "spreadsheet" or "presentation"
    kind: String,
    name: Option<String>,
}

/// Creates an empty office file from a built-in template, ready to open in the editor.
async fn create_document(
    State(state): State<AppState>,
    user: User,
    Json(body): Json<NewDocument>,
) -> Result<Json<Entry>> {
    let (default_name, ext, template): (&str, &str, &[u8]) = match body.kind.as_str() {
        "document" => (
            "Untitled document",
            "docx",
            include_bytes!("templates/blank.docx"),
        ),
        "spreadsheet" => (
            "Untitled spreadsheet",
            "xlsx",
            include_bytes!("templates/blank.xlsx"),
        ),
        "presentation" => (
            "Untitled presentation",
            "pptx",
            include_bytes!("templates/blank.pptx"),
        ),
        _ => return Err(bad("unknown document kind")),
    };
    let stem = validate_name(body.name.as_deref().unwrap_or(default_name))?;
    let name = if stem.to_lowercase().ends_with(&format!(".{ext}")) {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    };
    // Same path as an upload, so server folders, naming and permissions behave identically.
    writable_folder(&state.db, &user, body.parent_id).await?;
    let up = Upload {
        id: random_token(),
        parent_id: body.parent_id,
        name,
        size: template.len() as i64,
        received: template.len() as i64,
    };
    tokio::fs::write(state.cfg.upload_path(&up.id), template).await?;
    Ok(Json(finish_upload(&state, &user, up).await?))
}

/// Distinguishes a missing field (None) from an explicit null (Some(None)).
fn double_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct Update {
    name: Option<String>,
    /// Absent = don't move, null = move to root.
    #[serde(default, deserialize_with = "double_option")]
    parent_id: Option<Option<i64>>,
}

async fn update(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    Json(body): Json<Update>,
) -> Result<Json<Entry>> {
    let mut entry = get_modifiable(&state.db, &user, id).await?;
    if let Some(name) = &body.name {
        entry.name = validate_name(name)?.to_string();
    }
    if let Some(parent) = body.parent_id {
        let (owner, parent) = writable_folder(&state.db, &user, parent).await?;
        if owner != entry.owner_id {
            return Err(bad("items can't be moved into another person's drive"));
        }
        if let Some(pid) = parent
            && is_within(&state.db, pid, id).await?
        {
            return Err(bad("cannot move a folder into itself"));
        }
        entry.parent_id = parent;
    }
    // Inside server folders, apply the rename/move to the real files too.
    let new_disk = disk_dir(&state.db, entry.parent_id)
        .await?
        .map(|d| d.join(&entry.name));
    match (&entry.disk_path, &new_disk) {
        (None, None) => {}
        (Some(old), Some(new))
            if state.cfg.mount_of(old) == state.cfg.mount_of(&new.to_string_lossy()) => {}
        _ => {
            return Err(bad(
                "items can't be moved between server folders and the drive",
            ));
        }
    }
    let mut tx = state.db.begin().await?;
    let updated: Entry = sqlx::query_as(concat!(
        "UPDATE files SET name = ?, parent_id = ? WHERE id = ? RETURNING ",
        cols!()
    ))
    .bind(&entry.name)
    .bind(entry.parent_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if let (Some(old), Some(new)) = (&entry.disk_path, &new_disk)
        && std::path::Path::new(old) != new.as_path()
    {
        crate::mounts::rename_no_clobber(old, new).await?;
        tx.commit().await?;
        crate::mounts::repoint(&state.db, old, &new.to_string_lossy()).await?;
        return Ok(Json(entry_by_id(&state.db, id).await?));
    }
    tx.commit().await?;
    Ok(Json(updated))
}

async fn trash(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> Result<()> {
    let entry = get_modifiable(&state.db, &user, id).await?;
    if let Some(old) = &entry.disk_path {
        // Park server files in the mount's trash folder until restored or deleted.
        let dest = crate::mounts::trash_dir(&state, old)
            .await?
            .join(format!("{id}-{}", entry.name));
        crate::mounts::rename_no_clobber(old, &dest).await?;
        crate::mounts::repoint(&state.db, old, &dest.to_string_lossy()).await?;
    }
    sqlx::query(concat!(
        subtree!(),
        " UPDATE files SET trashed_at = ?2 WHERE id IN (SELECT id FROM sub) AND trashed_at IS NULL"
    ))
    .bind(id)
    .bind(now())
    .execute(&state.db)
    .await?;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct TrashEntry {
    #[serde(flatten)]
    #[sqlx(flatten)]
    entry: Entry,
    trashed_at: i64,
}

async fn list_trash(State(state): State<AppState>, user: User) -> Result<Json<Vec<TrashEntry>>> {
    Ok(Json(
        sqlx::query_as(concat!(trash_roots!(), " ORDER BY f.trashed_at DESC"))
            .bind(user.id)
            .fetch_all(&state.db)
            .await?,
    ))
}

async fn get_trash_root(db: &SqlitePool, user: &User, id: i64) -> Result<TrashEntry> {
    sqlx::query_as(concat!(trash_roots!(), " AND f.id = ?"))
        .bind(user.id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound)
}

async fn restore(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
) -> Result<Json<Entry>> {
    let item = get_trash_root(&state.db, &user, id).await?;
    let mut tx = state.db.begin().await?;
    // If the original folder is gone or trashed, restore into the drive root.
    let parent_ok = match item.entry.parent_id {
        Some(pid) => {
            sqlx::query_as::<_, (bool,)>(
                "SELECT EXISTS (SELECT 1 FROM files WHERE id = ? AND trashed_at IS NULL)",
            )
            .bind(pid)
            .fetch_one(&mut *tx)
            .await?
            .0
        }
        None => true,
    };
    let mut parent = if parent_ok {
        item.entry.parent_id
    } else {
        None
    };
    // Server files go back into their server folder, never into the drive root.
    if parent.is_none()
        && let Some(p) = &item.entry.disk_path
    {
        parent = Some(crate::mounts::root_of(&state, p).await?.id);
    }
    let name = unique_name(&mut tx, user.id, parent, &item.entry.name).await?;
    let new_disk = match &item.entry.disk_path {
        Some(_) => Some(
            disk_dir(&state.db, parent)
                .await?
                .ok_or_else(|| bad("the server folder is gone"))?
                .join(&name),
        ),
        None => None,
    };
    // Rename first: trashed rows are outside the unique index, so this can't conflict.
    let _: Entry = sqlx::query_as(concat!(
        "UPDATE files SET name = ?, parent_id = ? WHERE id = ? RETURNING ",
        cols!()
    ))
    .bind(name)
    .bind(parent)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(concat!(
        subtree!(),
        " UPDATE files SET trashed_at = NULL WHERE id IN (SELECT id FROM sub) AND trashed_at = ?2"
    ))
    .bind(id)
    .bind(item.trashed_at)
    .execute(&mut *tx)
    .await?;
    if let (Some(old), Some(new)) = (&item.entry.disk_path, &new_disk) {
        crate::mounts::rename_no_clobber(old, new).await?;
        tx.commit().await?;
        crate::mounts::repoint(&state.db, old, &new.to_string_lossy()).await?;
        return Ok(Json(entry_by_id(&state.db, id).await?));
    }
    let entry = sqlx::query_as(concat!("SELECT ", cols!(), " FROM files WHERE id = ?"))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(entry))
}

/// Permanently deletes `id` and everything below it, rows and contents.
async fn delete_tree(state: &AppState, id: i64) -> Result<()> {
    if let Some(path) = entry_by_id(&state.db, id).await?.disk_path {
        let res = match tokio::fs::symlink_metadata(&path).await {
            Ok(m) if m.is_dir() => tokio::fs::remove_dir_all(&path).await,
            Ok(_) => tokio::fs::remove_file(&path).await,
            Err(_) => Ok(()), // already gone on disk
        };
        res?;
    }
    let blobs: Vec<(i64,)> = sqlx::query_as(concat!(
        subtree!(),
        " SELECT f.id FROM files f JOIN sub ON f.id = sub.id WHERE f.is_dir = 0"
    ))
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    sqlx::query("DELETE FROM files WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    for (fid,) in blobs {
        remove_blob(&state.cfg, fid).await;
    }
    Ok(())
}

async fn purge(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> Result<()> {
    get_trash_root(&state.db, &user, id).await?;
    delete_tree(&state, id).await
}

async fn empty_trash(State(state): State<AppState>, user: User) -> Result<()> {
    let roots: Vec<TrashEntry> = sqlx::query_as(trash_roots!())
        .bind(user.id)
        .fetch_all(&state.db)
        .await?;
    for r in roots {
        delete_tree(&state, r.entry.id).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct SearchHit {
    #[serde(flatten)]
    #[sqlx(flatten)]
    entry: Entry,
    /// Folder path, e.g. "Photos/2026/".
    path: String,
}

async fn search(
    State(state): State<AppState>,
    user: User,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Vec<SearchHit>>> {
    let term = q.q.trim();
    if term.is_empty() {
        return Ok(Json(vec![]));
    }
    let pattern = format!(
        "%{}%",
        term.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let hits = sqlx::query_as(
        "WITH RECURSIVE m AS (
            SELECT id, parent_id FROM files
            WHERE owner_id = ?1 AND trashed_at IS NULL AND name LIKE ?2 ESCAPE '\\'
            ORDER BY is_dir DESC, name LIMIT 200),
         p(id, cur, path) AS (
            SELECT id, parent_id, '' FROM m
            UNION ALL SELECT p.id, f.parent_id, f.name || '/' || p.path FROM p JOIN files f ON f.id = p.cur)
         SELECT f.id, f.owner_id, f.parent_id, f.name, f.is_dir, f.size, f.mime, f.created_at,
                f.modified_at, f.disk_path, f.mount, f.read_only, p.path
         FROM p JOIN files f ON f.id = p.id WHERE p.cur IS NULL ORDER BY f.is_dir DESC, f.name",
    )
    .bind(user.id)
    .bind(pattern)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(hits))
}

/// RFC 5987 encoding for Content-Disposition filenames.
pub fn encode_filename(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Streams a file's contents with range support. Inline responses are sandboxed so
/// uploaded HTML/SVG can't run scripts on Drivn's origin.
pub async fn serve_entry(
    cfg: &Config,
    entry: &Entry,
    download: bool,
    req: Request,
) -> Result<Response> {
    if entry.is_dir {
        return Err(bad("cannot download a folder"));
    }
    let mime = if entry.mime.is_empty() {
        "application/octet-stream"
    } else {
        &entry.mime
    };
    let mut res = ServeFile::new_with_mime(
        cfg.content_path(entry),
        &mime
            .parse()
            .unwrap_or(mime_guess::mime::APPLICATION_OCTET_STREAM),
    )
    .oneshot(req)
    .await
    .unwrap_or_else(|never| match never {})
    .map(Body::new);
    if res.status() == StatusCode::NOT_FOUND {
        return Err(AppError::NotFound);
    }
    let disposition = format!(
        "{}; filename*=UTF-8''{}",
        if download { "attachment" } else { "inline" },
        encode_filename(&entry.name)
    );
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).unwrap(),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    Ok(res)
}

#[derive(Deserialize)]
pub struct ContentQuery {
    #[serde(default)]
    pub download: bool,
}

async fn content(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    Query(q): Query<ContentQuery>,
    req: Request,
) -> Result<Response> {
    let entry = get_readable(&state.db, &user, id).await?;
    serve_entry(&state.cfg, &entry, q.download, req).await
}

const THUMB_SIZE: u32 = 320;
const THUMB_MAX_SOURCE: i64 = 50 * 1024 * 1024;

pub fn can_thumbnail(entry: &Entry) -> bool {
    !entry.is_dir
        && entry.size <= THUMB_MAX_SOURCE
        && matches!(
            entry.mime.as_str(),
            "image/jpeg" | "image/png" | "image/webp" | "image/gif"
        )
}

/// PDFs have no renderer on the server; browsers render page 1 and upload it (`put_thumbnail`).
fn client_thumbnail(entry: &Entry) -> bool {
    !entry.is_dir && entry.mime == "application/pdf"
}

/// Decode any supported image and re-encode it as a bounded JPEG.
fn make_thumbnail(img: image::DynamicImage) -> std::result::Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.thumbnail(THUMB_SIZE, THUMB_SIZE)
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

pub async fn serve_thumbnail(cfg: &Config, entry: &Entry) -> Result<Response> {
    let thumb = cfg.thumb_path(entry.id);
    let cached = tokio::fs::read(&thumb).await;
    if !can_thumbnail(entry) && !(client_thumbnail(entry) && cached.is_ok()) {
        return Err(AppError::NotFound);
    }
    let data = match cached {
        Ok(d) => d,
        Err(_) => {
            let src = cfg.content_path(entry);
            let data =
                tokio::task::spawn_blocking(move || -> std::result::Result<Vec<u8>, String> {
                    let img = image::ImageReader::open(&src)
                        .map_err(|e| e.to_string())?
                        .with_guessed_format()
                        .map_err(|e| e.to_string())?
                        .decode()
                        .map_err(|e| e.to_string())?;
                    make_thumbnail(img)
                })
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?
                .map_err(|_| AppError::NotFound)?; // undecodable image: no thumbnail
            tokio::fs::write(&thumb, &data).await?;
            data
        }
    };
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=86400"),
        ],
        data,
    )
        .into_response())
}

async fn thumbnail(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
) -> Result<Response> {
    let entry = get_readable(&state.db, &user, id).await?;
    serve_thumbnail(&state.cfg, &entry).await
}

/// Store a browser-rendered preview for a PDF. Anyone who can read the file may set it once;
/// owners and editors may replace it. The upload is decoded and re-encoded, never stored as is.
async fn put_thumbnail(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<()> {
    let item = get_access(&state.db, &user, id).await?;
    if !client_thumbnail(&item.entry) {
        return Err(bad(
            "thumbnails are generated automatically for this file type",
        ));
    }
    let thumb = state.cfg.thumb_path(id);
    if item.access < Access::Edit && tokio::fs::try_exists(&thumb).await? {
        return Ok(());
    }
    if body.len() > 2 * 1024 * 1024 {
        return Err(AppError::PayloadTooLarge);
    }
    let data = tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&body).map_err(|e| e.to_string())?;
        make_thumbnail(img)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
    .map_err(|_| bad("not an image"))?;
    tokio::fs::write(&thumb, data).await?;
    Ok(())
}

// ---- Resumable uploads -------------------------------------------------------------------
//
// POST   /api/uploads            {parent_id, name, size} -> {id, received}
// PATCH  /api/uploads/{id}?offset=N   body = next chunk; offset must equal `received`
// GET    /api/uploads/{id}       -> {received}  (resume after a dropped connection)
// DELETE /api/uploads/{id}       cancel
// When `received == size` the file is created and returned as `file`.

#[derive(Deserialize)]
struct NewUpload {
    parent_id: Option<i64>,
    name: String,
    size: i64,
}

#[derive(Serialize)]
struct UploadStatus {
    id: String,
    received: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<Entry>,
}

#[derive(sqlx::FromRow)]
struct Upload {
    id: String,
    parent_id: Option<i64>,
    name: String,
    size: i64,
    received: i64,
}

async fn start_upload(
    State(state): State<AppState>,
    user: User,
    Json(body): Json<NewUpload>,
) -> Result<Json<UploadStatus>> {
    let name = validate_name(&body.name)?;
    if body.size < 0 {
        return Err(bad("invalid size"));
    }
    if state
        .cfg
        .max_upload
        .is_some_and(|max| body.size as u64 > max)
    {
        return Err(AppError::PayloadTooLarge);
    }
    let (_, parent) = writable_folder(&state.db, &user, body.parent_id).await?;
    let id = random_token();
    tokio::fs::File::create(state.cfg.upload_path(&id)).await?;
    sqlx::query("INSERT INTO uploads (id, owner_id, parent_id, name, size) VALUES (?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(user.id)
        .bind(parent)
        .bind(name)
        .bind(body.size)
        .execute(&state.db)
        .await?;
    let upload = get_upload(&state.db, &user, &id).await?;
    // Empty files are complete right away.
    let file = if body.size == 0 {
        Some(finish_upload(&state, &user, upload).await?)
    } else {
        None
    };
    Ok(Json(UploadStatus {
        id,
        received: 0,
        file,
    }))
}

async fn get_upload(db: &SqlitePool, user: &User, id: &str) -> Result<Upload> {
    sqlx::query_as(
        "SELECT id, parent_id, name, size, received FROM uploads WHERE id = ? AND owner_id = ?",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(db)
    .await?
    .ok_or(AppError::NotFound)
}

async fn upload_status(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> Result<Json<UploadStatus>> {
    let up = get_upload(&state.db, &user, &id).await?;
    Ok(Json(UploadStatus {
        id: up.id,
        received: up.received,
        file: None,
    }))
}

#[derive(Deserialize)]
struct ChunkQuery {
    offset: i64,
}

/// Removes the upload id from the active set when the request ends, however it ends.
struct ActiveGuard<'a>(&'a AppState, String);
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.active_uploads.lock().unwrap().remove(&self.1);
    }
}

async fn upload_chunk(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Query(q): Query<ChunkQuery>,
    body: Body,
) -> Result<Json<UploadStatus>> {
    let up = get_upload(&state.db, &user, &id).await?;
    if !state.active_uploads.lock().unwrap().insert(id.clone()) {
        return Err(AppError::Conflict("upload is busy".into()));
    }
    let _guard = ActiveGuard(&state, id.clone());
    if q.offset != up.received {
        return Err(AppError::Conflict(format!(
            "expected offset {}",
            up.received
        )));
    }

    let path = state.cfg.upload_path(&id);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .await?;
    file.set_len(up.received as u64).await?; // drop bytes of an earlier, interrupted chunk
    tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::End(0)).await?;
    let mut file = tokio::io::BufWriter::new(file);

    let mut received = up.received;
    let mut stream = body.into_data_stream();
    let mut failed = false;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            failed = true; // client went away; keep what we have
            break;
        };
        received += chunk.len() as i64;
        if received > up.size {
            return Err(bad("more data than announced"));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.into_inner().sync_data().await?;

    sqlx::query("UPDATE uploads SET received = ? WHERE id = ?")
        .bind(received)
        .bind(&id)
        .execute(&state.db)
        .await?;
    if failed {
        return Err(bad("upload interrupted"));
    }
    let done = received == up.size;
    let file = if done {
        Some(finish_upload(&state, &user, Upload { received, ..up }).await?)
    } else {
        None
    };
    Ok(Json(UploadStatus { id, received, file }))
}

async fn finish_upload(state: &AppState, user: &User, up: Upload) -> Result<Entry> {
    let mime = mime_guess::from_path(&up.name)
        .first_or_octet_stream()
        .to_string();
    // The target folder may have been trashed or unshared meanwhile: fall back to the uploader's root.
    let (owner, parent) = writable_folder(&state.db, user, up.parent_id)
        .await
        .unwrap_or((user.id, None));
    let dir = disk_dir(&state.db, parent).await?;
    let mut tx = state.db.begin().await?;
    let mut name = unique_name(&mut tx, owner, parent, &up.name).await?;
    // In server folders, also avoid files the index hasn't seen yet.
    if let Some(dir) = &dir {
        let mut n = 1;
        while tokio::fs::symlink_metadata(dir.join(&name)).await.is_ok() {
            name = numbered(&up.name, n);
            n += 1;
        }
    }
    let disk = dir.map(|d| d.join(&name));
    let entry: Entry = sqlx::query_as(concat!("INSERT INTO files (owner_id, parent_id, name, is_dir, size, mime, disk_path) VALUES (?, ?, ?, 0, ?, ?, ?)
         RETURNING ", cols!()))
        .bind(owner)
    .bind(parent)
    .bind(name)
    .bind(up.size)
    .bind(mime)
    .bind(disk.as_ref().map(|d| d.to_string_lossy().into_owned()))
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM uploads WHERE id = ?")
        .bind(&up.id)
        .execute(&mut *tx)
        .await?;
    crate::mounts::move_file(
        &state.cfg.upload_path(&up.id),
        &state.cfg.content_path(&entry),
    )
    .await?;
    tx.commit().await?;
    Ok(entry)
}

async fn cancel_upload(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> Result<()> {
    get_upload(&state.db, &user, &id).await?;
    sqlx::query("DELETE FROM uploads WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    let _ = tokio::fs::remove_file(state.cfg.upload_path(&id)).await;
    Ok(())
}

/// Drops uploads that haven't completed within a day.
pub async fn cleanup_stale_uploads(state: &AppState) -> Result<()> {
    let stale: Vec<(String,)> =
        sqlx::query_as("DELETE FROM uploads WHERE created_at < unixepoch() - 86400 RETURNING id")
            .fetch_all(&state.db)
            .await?;
    for (id,) in stale {
        let _ = tokio::fs::remove_file(state.cfg.upload_path(&id)).await;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use crate::testing::TestApp;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use serde_json::{Value, json};

    pub async fn upload(
        app: &TestApp,
        cookie: &str,
        parent: Option<i64>,
        name: &str,
        data: &[u8],
    ) -> Value {
        let res = app
            .req(
                "POST",
                "/api/uploads",
                Some(cookie),
                Some(json!({"parent_id": parent, "name": name, "size": data.len()})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{:?}", res.json());
        let id = res.json()["id"].as_str().unwrap().to_string();
        if data.is_empty() {
            return res.json()["file"].clone();
        }
        let req = Request::patch(format!("/api/uploads/{id}?offset=0"))
            .header(header::COOKIE, cookie)
            .body(Body::from(data.to_vec()))
            .unwrap();
        let res = app.send(req).await;
        assert_eq!(res.status, StatusCode::OK, "{:?}", res.json());
        res.json()["file"].clone()
    }

    pub async fn folder(app: &TestApp, cookie: &str, parent: Option<i64>, name: &str) -> i64 {
        let res = app
            .req(
                "POST",
                "/api/folders",
                Some(cookie),
                Some(json!({"parent_id": parent, "name": name})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{:?}", res.json());
        res.json()["id"].as_i64().unwrap()
    }

    fn names(v: &Value) -> Vec<String> {
        let mut n: Vec<String> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_string())
            .collect();
        n.sort();
        n
    }

    #[tokio::test]
    async fn folders_rename_move_and_conflicts() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let docs = folder(&app, &admin, None, "Docs").await;
        let sub = folder(&app, &admin, Some(docs), "Sub").await;

        // Same name in the same folder is rejected, case-insensitively.
        let dup = app
            .req(
                "POST",
                "/api/folders",
                Some(&admin),
                Some(json!({"name": "docs"})),
            )
            .await;
        assert_eq!(dup.status, StatusCode::CONFLICT);
        // Invalid names are rejected.
        let bad = app
            .req(
                "POST",
                "/api/folders",
                Some(&admin),
                Some(json!({"name": "../x"})),
            )
            .await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST);

        // Moving a folder into its own subfolder is rejected.
        let res = app
            .req(
                "PATCH",
                &format!("/api/files/{docs}"),
                Some(&admin),
                Some(json!({"parent_id": sub})),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);

        // Move Sub to the root and rename it.
        let res = app
            .req(
                "PATCH",
                &format!("/api/files/{sub}"),
                Some(&admin),
                Some(json!({"parent_id": null, "name": "Top"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK);
        let root = app
            .req("GET", "/api/files", Some(&admin), None)
            .await
            .json();
        assert_eq!(names(&root), ["Docs", "Top"]);

        let info = app
            .req("GET", &format!("/api/files/{docs}"), Some(&admin), None)
            .await
            .json();
        assert_eq!(info["owned"], true);
    }

    #[tokio::test]
    async fn users_cannot_see_each_others_files() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;
        let secret = folder(&app, &admin, None, "Secret").await;
        let file = upload(&app, &admin, Some(secret), "a.txt", b"hi").await;
        let fid = file["id"].as_i64().unwrap();

        assert!(
            app.req("GET", "/api/files", Some(&bob), None)
                .await
                .json()
                .as_array()
                .unwrap()
                .is_empty()
        );
        for path in [
            format!("/api/files?parent={secret}"),
            format!("/api/files/{fid}"),
            format!("/api/files/{fid}/content"),
        ] {
            assert_eq!(
                app.req("GET", &path, Some(&bob), None).await.status,
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
        assert_eq!(
            app.req("DELETE", &format!("/api/files/{fid}"), Some(&bob), None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        // Bob can't upload into admin's folder.
        let res = app
            .req(
                "POST",
                "/api/uploads",
                Some(&bob),
                Some(json!({"parent_id": secret, "name": "x", "size": 1})),
            )
            .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn resumable_upload_and_range_download() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let data: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let res = app
            .req(
                "POST",
                "/api/uploads",
                Some(&admin),
                Some(json!({"name": "big.bin", "size": data.len()})),
            )
            .await;
        let id = res.json()["id"].as_str().unwrap().to_string();

        let chunk = |offset: usize, bytes: &[u8]| {
            Request::patch(format!("/api/uploads/{id}?offset={offset}"))
                .header(header::COOKIE, &admin)
                .body(Body::from(bytes.to_vec()))
                .unwrap()
        };
        let res = app.send(chunk(0, &data[..4000])).await;
        assert_eq!(res.json()["received"], 4000);
        assert!(res.json()["file"].is_null());
        // Wrong offset (e.g. a retried chunk) is rejected; the client resumes from the status.
        assert_eq!(
            app.send(chunk(0, &data[..4000])).await.status,
            StatusCode::CONFLICT
        );
        let status = app
            .req("GET", &format!("/api/uploads/{id}"), Some(&admin), None)
            .await;
        assert_eq!(status.json()["received"], 4000);
        let res = app.send(chunk(4000, &data[4000..])).await;
        let fid = res.json()["file"]["id"].as_i64().unwrap();

        let full = app
            .req(
                "GET",
                &format!("/api/files/{fid}/content"),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(full.body, data);
        assert_eq!(full.headers[header::CONTENT_SECURITY_POLICY], "sandbox");

        let req = Request::get(format!("/api/files/{fid}/content?download=true"))
            .header(header::COOKIE, &admin)
            .header(header::RANGE, "bytes=100-199")
            .body(Body::empty())
            .unwrap();
        let part = app.send(req).await;
        assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.body, &data[100..200]);
        assert!(
            part.headers[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .starts_with("attachment")
        );
    }

    #[tokio::test]
    async fn uploads_get_unique_names() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        upload(&app, &admin, None, "report.pdf", b"1").await;
        let second = upload(&app, &admin, None, "report.pdf", b"2").await;
        assert_eq!(second["name"], "report (1).pdf");
        let empty = upload(&app, &admin, None, "empty.txt", b"").await;
        assert_eq!(empty["size"], 0);
    }

    #[tokio::test]
    async fn trash_restore_and_purge() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let docs = folder(&app, &admin, None, "Docs").await;
        let file = upload(&app, &admin, Some(docs), "a.txt", b"hello").await;
        let fid = file["id"].as_i64().unwrap();

        // Trashing a folder hides it and its contents; only the folder shows in the trash.
        app.req("DELETE", &format!("/api/files/{docs}"), Some(&admin), None)
            .await;
        assert!(
            app.req("GET", "/api/files", Some(&admin), None)
                .await
                .json()
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            app.req("GET", &format!("/api/files/{fid}"), Some(&admin), None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            names(
                &app.req("GET", "/api/trash", Some(&admin), None)
                    .await
                    .json()
            ),
            ["Docs"]
        );

        // A new "Docs" takes the name; restoring gets a unique name and brings the contents back.
        folder(&app, &admin, None, "Docs").await;
        let res = app
            .req(
                "POST",
                &format!("/api/trash/{docs}/restore"),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(res.json()["name"], "Docs (1)");
        assert_eq!(
            app.req(
                "GET",
                &format!("/api/files/{fid}/content"),
                Some(&admin),
                None
            )
            .await
            .body,
            b"hello"
        );

        // Purge removes rows and contents.
        app.req("DELETE", &format!("/api/files/{docs}"), Some(&admin), None)
            .await;
        assert_eq!(
            app.req("DELETE", &format!("/api/trash/{docs}"), Some(&admin), None)
                .await
                .status,
            StatusCode::OK
        );
        assert!(!app.state.cfg.blob_path(fid).exists());
        assert!(
            app.req("GET", "/api/trash", Some(&admin), None)
                .await
                .json()
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn search_finds_by_name_with_path() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let photos = folder(&app, &admin, None, "Photos").await;
        let y = folder(&app, &admin, Some(photos), "2026").await;
        upload(&app, &admin, Some(y), "Beach_100%.jpg", b"x").await;
        upload(&app, &admin, None, "notes.txt", b"x").await;

        let hits = app
            .req("GET", "/api/search?q=beach", Some(&admin), None)
            .await
            .json();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["path"], "Photos/2026/");
        // LIKE wildcards in the query are literal.
        let hits = app
            .req("GET", "/api/search?q=_100%25", Some(&admin), None)
            .await
            .json();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        let hits = app
            .req("GET", "/api/search?q=%25", Some(&admin), None)
            .await
            .json();
        assert_eq!(hits.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn thumbnails_for_images() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(800, 600, image::Rgb([200, 30, 30]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let file = upload(&app, &admin, None, "red.png", &png.into_inner()).await;
        let fid = file["id"].as_i64().unwrap();
        let res = app
            .req(
                "GET",
                &format!("/api/files/{fid}/thumbnail"),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(res.status, StatusCode::OK);
        let thumb = image::load_from_memory(&res.body).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (320, 240));

        let txt = upload(&app, &admin, None, "a.txt", b"x").await;
        let res = app
            .req(
                "GET",
                &format!("/api/files/{}/thumbnail", txt["id"]),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn pdf_thumbnails_come_from_the_browser() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;
        let pdf = upload(&app, &admin, None, "doc.pdf", b"%PDF-1.4").await["id"]
            .as_i64()
            .unwrap();
        let url = format!("/api/files/{pdf}/thumbnail");
        let get = || app.req("GET", &url, Some(&admin), None);
        let put = |cookie: &str, body: Vec<u8>| {
            app.send(
                Request::builder()
                    .method("PUT")
                    .uri(&url)
                    .header("cookie", cookie)
                    .body(Body::from(body))
                    .unwrap(),
            )
        };
        assert_eq!(get().await.status, StatusCode::NOT_FOUND);
        assert_eq!(
            put(&admin, b"not an image".to_vec()).await.status,
            StatusCode::BAD_REQUEST
        );
        // Others can't set one for files they can't read.
        assert_eq!(
            put(&bob, png(800, 1000)).await.status,
            StatusCode::NOT_FOUND
        );

        assert_eq!(put(&admin, png(800, 1000)).await.status, StatusCode::OK);
        let res = get().await;
        assert_eq!(res.status, StatusCode::OK);
        let thumb = image::load_from_memory(&res.body).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (256, 320));
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, image::Rgb([255, 255, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn new_office_documents_from_templates() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let docs = folder(&app, &admin, None, "Docs").await;
        for (kind, name) in [
            ("document", "Untitled document.docx"),
            ("spreadsheet", "Untitled spreadsheet.xlsx"),
            ("presentation", "Untitled presentation.pptx"),
        ] {
            let res = app
                .req(
                    "POST",
                    "/api/documents",
                    Some(&admin),
                    Some(json!({"kind": kind, "parent_id": docs})),
                )
                .await;
            assert_eq!(res.status, StatusCode::OK);
            let e = res.json();
            assert_eq!(e["name"], name);
            assert_eq!(e["parent_id"], docs);
            let body = app
                .req(
                    "GET",
                    &format!("/api/files/{}/content", e["id"]),
                    Some(&admin),
                    None,
                )
                .await
                .body;
            assert!(
                body.starts_with(b"PK"),
                "{kind} template is a ZIP container"
            );
        }
        // Same name again gets a number; custom names keep their extension.
        let e = app
            .req(
                "POST",
                "/api/documents",
                Some(&admin),
                Some(json!({"kind": "document", "parent_id": docs})),
            )
            .await
            .json();
        assert_eq!(e["name"], "Untitled document (1).docx");
        let e = app
            .req(
                "POST",
                "/api/documents",
                Some(&admin),
                Some(json!({"kind": "spreadsheet", "name": "Budget"})),
            )
            .await
            .json();
        assert_eq!(e["name"], "Budget.xlsx");
        let res = app
            .req(
                "POST",
                "/api/documents",
                Some(&admin),
                Some(json!({"kind": "video"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);
    }
}

//! Folder and multi-selection downloads as ZIP, streamed so memory stays flat for any size.

use std::collections::HashSet;
use std::io::{self, Write};
use std::sync::Arc;

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::Response,
    routing::get,
};
use axum_extra::extract::CookieJar;
use serde::Deserialize;
use sqlx::SqlitePool;
use tokio::sync::mpsc;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    AppState, Config,
    auth::User,
    error::{AppError, Result, bad},
    files::{self, Entry, encode_filename},
    shares,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/zip", get(zip_own))
        .route("/api/public/{token}/zip", get(zip_public))
}

#[derive(Deserialize)]
struct ZipQuery {
    /// Comma-separated item ids.
    ids: String,
}

fn parse_ids(ids: &str) -> Result<Vec<i64>> {
    let ids: Vec<i64> = ids
        .split(',')
        .map(|s| s.trim().parse().map_err(|_| bad("invalid ids")))
        .collect::<Result<_>>()?;
    if ids.is_empty() || ids.len() > 1000 {
        return Err(bad("select between 1 and 1000 items"));
    }
    Ok(ids)
}

async fn zip_own(
    State(state): State<AppState>,
    user: User,
    Query(q): Query<ZipQuery>,
) -> Result<Response> {
    let mut roots = Vec::new();
    for id in parse_ids(&q.ids)? {
        roots.push(files::get_readable(&state.db, &user, id).await?);
    }
    stream_zip(&state.db, &state.cfg, roots).await
}

async fn zip_public(
    State(state): State<AppState>,
    jar: CookieJar,
    Path(token): Path<String>,
    Query(q): Query<ZipQuery>,
) -> Result<Response> {
    let link = shares::open_link(&state, &jar, &token).await?;
    let mut roots = Vec::new();
    for id in parse_ids(&q.ids)? {
        roots.push(shares::link_item(&state, &link, id).await?);
    }
    stream_zip(&state.db, &state.cfg, roots).await
}

/// One archive member: path inside the ZIP and, for files, the blob id and size.
struct Member {
    path: String,
    /// Files: where the contents are on disk, and the size.
    file: Option<(std::path::PathBuf, i64)>,
}

async fn members(db: &SqlitePool, cfg: &Config, roots: &[Entry]) -> Result<Vec<Member>> {
    let mut out = Vec::new();
    let mut top = HashSet::new();
    for root in roots {
        // Items from different folders (e.g. search results) can share a name.
        let mut name = root.name.clone();
        let mut n = 1;
        while !top.insert(name.to_lowercase()) {
            name = files::numbered(&root.name, n);
            n += 1;
        }
        let rows: Vec<(i64, String, bool, i64, Option<String>)> = sqlx::query_as(
            "WITH RECURSIVE t(id, path, is_dir, size, disk_path) AS (
                SELECT id, ?2, is_dir, size, disk_path FROM files WHERE id = ?1
                UNION ALL SELECT f.id, t.path || '/' || f.name, f.is_dir, f.size, f.disk_path
                FROM files f JOIN t ON f.parent_id = t.id WHERE f.trashed_at IS NULL)
             SELECT id, path, is_dir, size, disk_path FROM t ORDER BY path",
        )
        .bind(root.id)
        .bind(&name)
        .fetch_all(db)
        .await?;
        out.extend(
            rows.into_iter()
                .map(|(id, path, is_dir, size, disk)| Member {
                    path,
                    file: (!is_dir)
                        .then(|| (disk.map_or_else(|| cfg.blob_path(id), Into::into), size)),
                }),
        );
    }
    Ok(out)
}

/// `Write` end of a bounded channel that feeds the response body.
struct ChannelWriter(mpsc::Sender<io::Result<Bytes>>);

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "client went away"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_zip(members: Vec<Member>, out: ChannelWriter) -> zip::result::ZipResult<()> {
    let mut zip = ZipWriter::new_stream(io::BufWriter::with_capacity(256 * 1024, out));
    // Stored, not deflated: most drive content (photos, video, office files) is already
    // compressed, and this keeps CPU low on small machines.
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for m in members {
        match m.file {
            None => zip.add_directory(m.path, opts)?,
            Some((blob, size)) => {
                zip.start_file(m.path, opts.large_file(size >= u32::MAX as i64))?;
                io::copy(&mut std::fs::File::open(blob)?, &mut zip)?;
            }
        }
    }
    zip.finish()?.flush()?;
    Ok(())
}

async fn stream_zip(db: &SqlitePool, cfg: &Arc<Config>, roots: Vec<Entry>) -> Result<Response> {
    let filename = match &roots[..] {
        [one] if one.is_dir => format!("{}.zip", one.name),
        _ => "drivn-download.zip".into(),
    };
    let members = members(db, cfg, &roots).await?;
    let (tx, mut rx) = mpsc::channel(8);
    tokio::task::spawn_blocking(move || {
        if let Err(e) = write_zip(members, ChannelWriter(tx.clone())) {
            // Abort the body so the client sees a failed download, not a truncated ZIP.
            let _ = tx.blocking_send(Err(io::Error::other(e)));
        }
    });
    let body = Body::from_stream(futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx)));
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        encode_filename(&filename)
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&disposition).map_err(|e| AppError::Internal(e.to_string()))?,
        )
        .header(header::CACHE_CONTROL, "private, no-store")
        .body(body)
        .map_err(|e| AppError::Internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use crate::files::tests::{folder, upload};
    use crate::testing::TestApp;
    use axum::http::StatusCode;
    use std::io::Read;

    #[tokio::test]
    async fn folder_and_selection_as_zip() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let docs = folder(&app, &admin, None, "Docs").await;
        let sub = folder(&app, &admin, Some(docs), "Sub").await;
        upload(&app, &admin, Some(docs), "a.txt", b"alpha").await;
        upload(&app, &admin, Some(sub), "b.txt", b"beta").await;
        let gone = upload(&app, &admin, Some(sub), "gone.txt", b"x").await["id"]
            .as_i64()
            .unwrap();
        app.req("DELETE", &format!("/api/files/{gone}"), Some(&admin), None)
            .await;
        let top = upload(&app, &admin, None, "top.txt", b"top").await["id"]
            .as_i64()
            .unwrap();

        let res = app
            .req("GET", &format!("/api/zip?ids={docs}"), Some(&admin), None)
            .await;
        assert_eq!(res.status, StatusCode::OK);
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(res.body)).unwrap();
        let mut names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(
            names,
            ["Docs/", "Docs/Sub/", "Docs/Sub/b.txt", "Docs/a.txt"]
        );
        let mut s = String::new();
        zip.by_name("Docs/Sub/b.txt")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "beta");

        let res = app
            .req(
                "GET",
                &format!("/api/zip?ids={docs},{top}"),
                Some(&admin),
                None,
            )
            .await;
        let zip = zip::ZipArchive::new(std::io::Cursor::new(res.body)).unwrap();
        assert!(zip.file_names().any(|n| n.unwrap() == "top.txt"));

        // Other users can't zip what isn't shared with them.
        let bob = app.user(&admin, "bob").await;
        let res = app
            .req("GET", &format!("/api/zip?ids={docs}"), Some(&bob), None)
            .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND);
    }
}

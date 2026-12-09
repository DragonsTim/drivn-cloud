//! Server folders mounted into the drive, e.g. `DRIVN_MOUNTS=Media=/mnt/media,Backups=/srv/backup:ro`.
//!
//! Each mount shows up as a folder in the first admin's drive (shareable like any folder). Its
//! contents are indexed into the `files` table with their real `disk_path`, so browsing, search,
//! sharing, thumbnails, ZIP and office editing work unchanged. Changes made in Drivn are applied to
//! the files on disk; changes made on disk are picked up when a folder is opened and by an hourly
//! full scan. Trashed items move to `<mount>/.drivn-trash/` until restored or deleted.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::SqlitePool;

use crate::{
    AppState,
    error::{AppError, Result, bad},
    files::{Entry, validate_name},
};

pub const TRASH_DIR: &str = ".drivn-trash";

#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub name: String,
    pub path: PathBuf,
    pub read_only: bool,
}

/// Parses `Name=/path[:ro],Other=/path`.
pub fn parse(spec: &str) -> std::result::Result<Vec<Mount>, String> {
    let mut mounts = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, path) = part
            .split_once('=')
            .ok_or_else(|| format!("expected Name=/path, got {part:?}"))?;
        let (path, read_only) = match path.strip_suffix(":ro") {
            Some(p) => (p, true),
            None => (path.strip_suffix(":rw").unwrap_or(path), false),
        };
        let name = validate_name(name).map_err(|_| format!("invalid mount name {name:?}"))?;
        let path = PathBuf::from(path.trim_end_matches('/'));
        if !path.is_absolute() {
            return Err(format!("mount path must be absolute: {}", path.display()));
        }
        mounts.push(Mount {
            name: name.into(),
            path,
            read_only,
        });
    }
    Ok(mounts)
}

impl crate::Config {
    /// The mount containing `path`, if any.
    pub fn mount_of(&self, path: &str) -> Option<&Mount> {
        let path = Path::new(path);
        self.mounts.iter().find(|m| path.starts_with(&m.path))
    }

    /// Where an item's contents live on disk.
    pub fn content_path(&self, entry: &Entry) -> PathBuf {
        match &entry.disk_path {
            Some(p) => PathBuf::from(p),
            None => self.blob_path(entry.id),
        }
    }
}

/// Creates the folder rows for configured mounts and drops rows of mounts no longer configured
/// (only the index; nothing on disk is touched).
pub async fn ensure_roots(state: &AppState) -> Result<()> {
    let configured: Vec<String> = state.cfg.mounts.iter().map(|m| path_str(&m.path)).collect();
    let existing: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, disk_path FROM files WHERE mount = 1")
            .fetch_all(&state.db)
            .await?;
    for (id, path) in &existing {
        if !configured.contains(path) {
            sqlx::query("DELETE FROM files WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
        }
    }
    let Some((admin,)) =
        sqlx::query_as::<_, (i64,)>("SELECT id FROM users WHERE is_admin = 1 ORDER BY id LIMIT 1")
            .fetch_optional(&state.db)
            .await?
    else {
        return Ok(()); // created after first-run setup
    };
    for m in &state.cfg.mounts {
        let path = path_str(&m.path);
        if existing.iter().any(|(_, p)| *p == path) {
            sqlx::query(
                "UPDATE files SET read_only = ?2
                 WHERE disk_path = ?1 OR substr(disk_path, 1, length(?1) + 1) = ?1 || '/'",
            )
            .bind(&path)
            .bind(m.read_only)
            .execute(&state.db)
            .await?;
            continue;
        }
        if !m.path.is_dir() {
            eprintln!(
                "mount {:?}: {} is not a directory, skipped",
                m.name,
                m.path.display()
            );
            continue;
        }
        let mut tx = state.db.begin().await?;
        let name = crate::files::unique_name(&mut tx, admin, None, &m.name).await?;
        sqlx::query("INSERT INTO files (owner_id, parent_id, name, is_dir, disk_path, mount, read_only) VALUES (?, NULL, ?, 1, ?, 1, ?)")
            .bind(admin)
            .bind(name)
            .bind(&path)
            .bind(m.read_only)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Brings the index of one mounted folder in line with the disk: adds new entries, drops
/// vanished ones, updates changed files. Returns the subfolders (for a full scan).
pub async fn sync_dir(state: &AppState, dir: &Entry) -> Result<Vec<Entry>> {
    let Some(dir_path) = dir.disk_path.clone() else {
        return Ok(Vec::new());
    };
    let listing =
        tokio::task::spawn_blocking(move || -> std::io::Result<Vec<(String, bool, i64, i64)>> {
            let mut out = Vec::new();
            for item in std::fs::read_dir(&dir_path)? {
                let item = item?;
                // Symlinks are skipped so a mount can't expose anything outside its folder.
                let meta = item.path().symlink_metadata()?;
                if meta.file_type().is_symlink() {
                    continue;
                }
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                if name == TRASH_DIR || name.starts_with(".drivn-") || validate_name(&name).is_err()
                {
                    continue;
                }
                out.push((name, meta.is_dir(), meta.len() as i64, mtime(&meta)));
            }
            Ok(out)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    let known: Vec<Entry> = sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE parent_id = ? AND trashed_at IS NULL"
    ))
    .bind(dir.id)
    .fetch_all(&state.db)
    .await?;
    let base = PathBuf::from(dir.disk_path.as_deref().unwrap_or_default());
    let mut subdirs = Vec::new();
    let mut tx = state.db.begin().await?;
    for k in &known {
        if !listing
            .iter()
            .any(|(n, is_dir, ..)| *n == k.name && *is_dir == k.is_dir)
        {
            sqlx::query("DELETE FROM files WHERE id = ?")
                .bind(k.id)
                .execute(&mut *tx)
                .await?;
            let _ = tokio::fs::remove_file(state.cfg.thumb_path(k.id)).await;
        }
    }
    for (name, is_dir, size, modified) in listing {
        let path = path_str(&base.join(&name));
        match known.iter().find(|k| k.name == name && k.is_dir == is_dir) {
            Some(k) => {
                if !is_dir && (k.size != size || k.modified_at != modified) {
                    sqlx::query(
                        "UPDATE files SET size = ?, modified_at = ?, disk_path = ? WHERE id = ?",
                    )
                    .bind(size)
                    .bind(modified)
                    .bind(&path)
                    .bind(k.id)
                    .execute(&mut *tx)
                    .await?;
                    let _ = tokio::fs::remove_file(state.cfg.thumb_path(k.id)).await;
                }
                if is_dir {
                    subdirs.push(k.clone());
                }
            }
            None => {
                let mime = if is_dir {
                    String::new()
                } else {
                    mime_guess::from_path(&name)
                        .first_or_octet_stream()
                        .to_string()
                };
                // shortcut: names differing only in case collide with the unique index and are
                // skipped; fine for typical media folders, revisit if case-sensitive trees matter.
                let row: Option<Entry> = sqlx::query_as(concat!(
                    "INSERT INTO files (owner_id, parent_id, name, is_dir, size, mime, modified_at, disk_path, read_only)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING RETURNING ",
                    cols!()
                ))
                .bind(dir.owner_id)
                .bind(dir.id)
                .bind(&name)
                .bind(is_dir)
                .bind(if is_dir { 0 } else { size })
                .bind(mime)
                .bind(modified)
                .bind(&path)
                .bind(dir.read_only)
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(row) = row
                    && is_dir
                {
                    subdirs.push(row);
                }
            }
        }
    }
    tx.commit().await?;
    Ok(subdirs)
}

/// Re-indexes every mount completely.
pub async fn scan_all(state: &AppState) -> Result<()> {
    ensure_roots(state).await?;
    let mut queue: Vec<Entry> =
        sqlx::query_as(concat!("SELECT ", cols!(), " FROM files WHERE mount = 1"))
            .fetch_all(&state.db)
            .await?;
    while let Some(dir) = queue.pop() {
        match sync_dir(state, &dir).await {
            Ok(sub) => queue.extend(sub),
            Err(e) => eprintln!("mount scan of {:?} failed: {e:?}", dir.disk_path),
        }
    }
    Ok(())
}

/// Scans all mounts at startup and then every hour.
pub fn spawn_scanner(state: AppState) {
    tokio::spawn(async move {
        if state.cfg.mounts.is_empty() {
            // Only drop folders of mounts removed from the config.
            if let Err(e) = ensure_roots(&state).await {
                eprintln!("removing old server folders failed: {e:?}");
            }
            return;
        }
        loop {
            if let Err(e) = scan_all(&state).await {
                eprintln!("mount scan failed: {e:?}");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

/// Renames `from` to `to` on disk without replacing anything already there.
pub async fn rename_no_clobber(from: &str, to: &Path) -> Result<()> {
    if tokio::fs::symlink_metadata(to).await.is_ok() {
        return Err(AppError::Conflict(
            "an item with this name already exists on the server".into(),
        ));
    }
    tokio::fs::rename(from, to).await?;
    Ok(())
}

/// Moves a file into place, also across filesystems (uploads are staged in the data dir).
pub async fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    match tokio::fs::rename(from, to).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            tokio::fs::copy(from, to).await?;
            tokio::fs::remove_file(from).await
        }
        Err(e) => Err(e),
    }
}

/// After moving an item on disk, points it and everything below it at the new location.
pub async fn repoint(db: &SqlitePool, old: &str, new: &str) -> Result<()> {
    sqlx::query(
        "UPDATE files SET disk_path = ?2 || substr(disk_path, length(?1) + 1)
         WHERE disk_path = ?1 OR substr(disk_path, 1, length(?1) + 1) = ?1 || '/'",
    )
    .bind(old)
    .bind(new)
    .execute(db)
    .await?;
    Ok(())
}

/// The trash folder of the mount containing `path`, created on demand.
pub async fn trash_dir(state: &AppState, path: &str) -> Result<PathBuf> {
    let mount = state
        .cfg
        .mount_of(path)
        .ok_or_else(|| bad("not inside a mount"))?;
    let dir = mount.path.join(TRASH_DIR);
    tokio::fs::create_dir_all(&dir).await?;
    Ok(dir)
}

/// The folder row of the mount containing `path`.
pub async fn root_of(state: &AppState, path: &str) -> Result<Entry> {
    let mount = state.cfg.mount_of(path).ok_or(AppError::NotFound)?;
    sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE mount = 1 AND disk_path = ?"
    ))
    .bind(path_str(&mount.path))
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mount_spec() {
        let m = parse("Media=/mnt/media/, Backups=/srv/backup:ro").unwrap();
        assert_eq!(
            m[0],
            Mount {
                name: "Media".into(),
                path: "/mnt/media".into(),
                read_only: false
            }
        );
        assert_eq!(
            m[1],
            Mount {
                name: "Backups".into(),
                path: "/srv/backup".into(),
                read_only: true
            }
        );
        assert!(parse("Media=relative/path").is_err());
        assert!(parse("/mnt/media").is_err());
        assert!(parse("").unwrap().is_empty());
    }

    use crate::files::tests::{folder, upload};
    use crate::testing::TestApp;
    use axum::http::StatusCode;
    use serde_json::{Value, json};

    fn find(list: &Value, name: &str) -> i64 {
        list.as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("{name} not listed: {list}"))["id"]
            .as_i64()
            .unwrap()
    }

    #[tokio::test]
    async fn server_folders_mirror_the_disk() {
        let disk = std::env::temp_dir().join(format!("drivn-mount-{}", crate::random_token()));
        let ro = disk.with_extension("ro");
        std::fs::create_dir_all(disk.join("Movies")).unwrap();
        std::fs::create_dir_all(&ro).unwrap();
        std::fs::write(disk.join("Movies/clip.txt"), "frames").unwrap();
        std::fs::write(ro.join("old.txt"), "keep").unwrap();
        let app = TestApp::with_mounts(vec![
            Mount {
                name: "Media".into(),
                path: disk.clone(),
                read_only: false,
            },
            Mount {
                name: "Archive".into(),
                path: ro.clone(),
                read_only: true,
            },
        ])
        .await;
        let admin = app.admin().await;

        let root = app
            .req("GET", "/api/files", Some(&admin), None)
            .await
            .json();
        let media = find(&root, "Media");
        assert_eq!(
            root.as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == media)
                .unwrap()["mount"],
            true
        );
        let movies = find(
            &app.req(
                "GET",
                &format!("/api/files?parent={media}"),
                Some(&admin),
                None,
            )
            .await
            .json(),
            "Movies",
        );
        let clip = find(
            &app.req(
                "GET",
                &format!("/api/files?parent={movies}"),
                Some(&admin),
                None,
            )
            .await
            .json(),
            "clip.txt",
        );
        assert_eq!(
            app.req(
                "GET",
                &format!("/api/files/{clip}/content"),
                Some(&admin),
                None
            )
            .await
            .body,
            b"frames"
        );

        // Uploads and new folders land on disk.
        upload(&app, &admin, Some(movies), "new.txt", b"uploaded").await;
        assert_eq!(
            std::fs::read(disk.join("Movies/new.txt")).unwrap(),
            b"uploaded"
        );
        let docs = folder(&app, &admin, Some(media), "Docs").await;
        assert!(disk.join("Docs").is_dir());

        // Rename and move apply to the files.
        let ok = |r: crate::testing::Res| {
            assert_eq!(
                r.status,
                StatusCode::OK,
                "{}",
                String::from_utf8_lossy(&r.body)
            )
        };
        ok(app
            .req(
                "PATCH",
                &format!("/api/files/{clip}"),
                Some(&admin),
                Some(json!({"name": "clip2.txt", "parent_id": docs})),
            )
            .await);
        assert_eq!(
            std::fs::read(disk.join("Docs/clip2.txt")).unwrap(),
            b"frames"
        );
        assert!(!disk.join("Movies/clip.txt").exists());
        ok(app
            .req(
                "PATCH",
                &format!("/api/files/{docs}"),
                Some(&admin),
                Some(json!({"name": "Papers"})),
            )
            .await);
        assert_eq!(
            app.req(
                "GET",
                &format!("/api/files/{clip}/content"),
                Some(&admin),
                None
            )
            .await
            .body,
            b"frames"
        );

        // Nothing moves between the drive and a server folder.
        let mine = upload(&app, &admin, None, "mine.txt", b"x").await["id"]
            .as_i64()
            .unwrap();
        let res = app
            .req(
                "PATCH",
                &format!("/api/files/{mine}"),
                Some(&admin),
                Some(json!({"parent_id": movies})),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);
        // The mount itself can't be renamed or trashed.
        let res = app
            .req("DELETE", &format!("/api/files/{media}"), Some(&admin), None)
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);

        // Trash parks the file, restore brings it back, purge deletes it.
        ok(app
            .req("DELETE", &format!("/api/files/{clip}"), Some(&admin), None)
            .await);
        assert!(!disk.join("Papers/clip2.txt").exists());
        assert!(
            disk.join(TRASH_DIR)
                .join(format!("{clip}-clip2.txt"))
                .exists()
        );
        ok(app
            .req(
                "POST",
                &format!("/api/trash/{clip}/restore"),
                Some(&admin),
                None,
            )
            .await);
        assert!(disk.join("Papers/clip2.txt").exists());
        ok(app
            .req("DELETE", &format!("/api/files/{clip}"), Some(&admin), None)
            .await);
        ok(app
            .req("DELETE", &format!("/api/trash/{clip}"), Some(&admin), None)
            .await);
        assert!(
            !disk
                .join(TRASH_DIR)
                .join(format!("{clip}-clip2.txt"))
                .exists()
        );

        // Changes made directly on disk show up when the folder is opened.
        std::fs::write(disk.join("Movies/outside.txt"), "hi").unwrap();
        std::fs::remove_file(disk.join("Movies/new.txt")).unwrap();
        let list = app
            .req(
                "GET",
                &format!("/api/files?parent={movies}"),
                Some(&admin),
                None,
            )
            .await
            .json();
        find(&list, "outside.txt");
        assert!(!list.to_string().contains("new.txt"));
        // The trash folder is never listed.
        assert!(
            !app.req(
                "GET",
                &format!("/api/files?parent={media}"),
                Some(&admin),
                None
            )
            .await
            .json()
            .to_string()
            .contains(TRASH_DIR)
        );

        // ZIP and search see server files.
        let res = app
            .req("GET", &format!("/api/zip?ids={movies}"), Some(&admin), None)
            .await;
        let zip = zip::ZipArchive::new(std::io::Cursor::new(res.body)).unwrap();
        assert!(zip.file_names().any(|n| n.unwrap() == "Movies/outside.txt"));
        assert!(
            app.req("GET", "/api/search?q=outside", Some(&admin), None)
                .await
                .json()
                .to_string()
                .contains("outside.txt")
        );

        // Read-only mounts can be browsed but not changed, not even by the owner.
        let archive = find(&root, "Archive");
        let old = find(
            &app.req(
                "GET",
                &format!("/api/files?parent={archive}"),
                Some(&admin),
                None,
            )
            .await
            .json(),
            "old.txt",
        );
        assert_eq!(
            app.req("GET", &format!("/api/files/{archive}"), Some(&admin), None)
                .await
                .json()["access"],
            "view"
        );
        let res = app
            .req(
                "POST",
                "/api/folders",
                Some(&admin),
                Some(json!({"name": "X", "parent_id": archive})),
            )
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);
        let res = app
            .req("DELETE", &format!("/api/files/{old}"), Some(&admin), None)
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);
        assert!(ro.join("old.txt").exists());

        let _ = std::fs::remove_dir_all(&disk);
        let _ = std::fs::remove_dir_all(&ro);
    }
}

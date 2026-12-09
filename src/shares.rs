//! Share links (password, expiry) and read-only sharing with other users (phase 2).

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    response::Response,
    routing::{delete, get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    auth::{self, User},
    error::{AppError, Result, bad},
    files::{self, ContentQuery, Entry},
    now, random_token,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/files/{id}/links", get(list_links).post(create_link))
        .route("/api/links/{id}", delete(delete_link))
        .route("/api/files/{id}/shares", get(list_shares).post(add_share))
        .route("/api/files/{id}/shares/{user_id}", delete(remove_share))
        .route("/api/shared", get(shared_with_me))
        .route("/api/public/{token}", get(public_info))
        .route("/api/public/{token}/unlock", post(unlock))
        .route("/api/public/{token}/files", get(public_list))
        .route(
            "/api/public/{token}/files/{id}/content",
            get(public_content),
        )
        .route(
            "/api/public/{token}/files/{id}/thumbnail",
            get(public_thumbnail),
        )
}

#[derive(Serialize, sqlx::FromRow)]
struct Link {
    id: i64,
    token: String,
    has_password: bool,
    expires_at: Option<i64>,
    created_at: i64,
}

async fn list_links(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Link>>> {
    files::get_owned(&state.db, &user, id).await?;
    Ok(Json(
        sqlx::query_as(
            "SELECT id, token, password_hash IS NOT NULL AS has_password, expires_at, created_at
             FROM share_links WHERE file_id = ? ORDER BY created_at",
        )
        .bind(id)
        .fetch_all(&state.db)
        .await?,
    ))
}

#[derive(Deserialize)]
struct NewLink {
    password: Option<String>,
    expires_at: Option<i64>,
}

async fn create_link(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    Json(body): Json<NewLink>,
) -> Result<Json<Link>> {
    files::get_owned(&state.db, &user, id).await?;
    if body.expires_at.is_some_and(|t| t <= now()) {
        return Err(bad("expiry must be in the future"));
    }
    let password_hash = match body.password.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => Some(auth::hash_password(p).await?),
        None => None,
    };
    let link = sqlx::query_as(
        "INSERT INTO share_links (token, file_id, password_hash, expires_at) VALUES (?, ?, ?, ?)
         RETURNING id, token, password_hash IS NOT NULL AS has_password, expires_at, created_at",
    )
    .bind(random_token())
    .bind(id)
    .bind(password_hash)
    .bind(body.expires_at)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(link))
}

async fn delete_link(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> Result<()> {
    let res = sqlx::query(
        "DELETE FROM share_links WHERE id = ? AND file_id IN (SELECT id FROM files WHERE owner_id = ?)",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct Share {
    user_id: i64,
    username: String,
    can_edit: bool,
}

async fn list_shares(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Share>>> {
    files::get_owned(&state.db, &user, id).await?;
    Ok(Json(
        sqlx::query_as(
            "SELECT u.id AS user_id, u.username, s.can_edit FROM user_shares s JOIN users u ON u.id = s.user_id
             WHERE s.file_id = ? ORDER BY u.username",
        )
        .bind(id)
        .fetch_all(&state.db)
        .await?,
    ))
}

#[derive(Deserialize)]
struct NewShare {
    username: String,
    #[serde(default)]
    can_edit: bool,
}

async fn add_share(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    Json(body): Json<NewShare>,
) -> Result<Json<Share>> {
    files::get_owned(&state.db, &user, id).await?;
    let target: (i64, String) = sqlx::query_as("SELECT id, username FROM users WHERE username = ?")
        .bind(body.username.trim())
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| bad("no user with this name"))?;
    if target.0 == user.id {
        return Err(bad("you already own this item"));
    }
    // Sharing again with the same user changes their role.
    sqlx::query(
        "INSERT INTO user_shares (file_id, user_id, can_edit) VALUES (?, ?, ?)
         ON CONFLICT (file_id, user_id) DO UPDATE SET can_edit = excluded.can_edit",
    )
    .bind(id)
    .bind(target.0)
    .bind(body.can_edit)
    .execute(&state.db)
    .await?;
    Ok(Json(Share {
        user_id: target.0,
        username: target.1,
        can_edit: body.can_edit,
    }))
}

async fn remove_share(
    State(state): State<AppState>,
    user: User,
    Path((id, user_id)): Path<(i64, i64)>,
) -> Result<()> {
    files::get_owned(&state.db, &user, id).await?;
    sqlx::query("DELETE FROM user_shares WHERE file_id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(&state.db)
        .await?;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct SharedEntry {
    #[serde(flatten)]
    #[sqlx(flatten)]
    entry: Entry,
    owner: String,
    can_edit: bool,
}

async fn shared_with_me(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<Vec<SharedEntry>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT f.id, f.owner_id, f.parent_id, f.name, f.is_dir, f.size, f.mime, f.created_at,
                    f.modified_at, f.disk_path, f.mount, f.read_only, u.username AS owner, s.can_edit
             FROM user_shares s JOIN files f ON f.id = s.file_id JOIN users u ON u.id = f.owner_id
             WHERE s.user_id = ? AND f.trashed_at IS NULL ORDER BY s.created_at DESC",
        )
        .bind(user.id)
        .fetch_all(&state.db)
        .await?,
    ))
}

// ---- Public access via link token -------------------------------------------------------

pub struct ValidLink {
    token: String,
    password_hash: Option<String>,
    root: Entry,
}

fn unlock_cookie_name(token: &str) -> String {
    format!("drivn_link_{token}")
}

/// Message signed into the unlock cookie; changes (and invalidates the cookie) if the password changes.
fn unlock_message(link: &ValidLink) -> String {
    format!(
        "link:{}:{}",
        link.token,
        link.password_hash.as_deref().unwrap_or("")
    )
}

async fn find_link(state: &AppState, token: &str) -> Result<ValidLink> {
    let row: (String, Option<String>, i64) = sqlx::query_as(
        "SELECT token, password_hash, file_id FROM share_links
         WHERE token = ? AND (expires_at IS NULL OR expires_at > unixepoch())",
    )
    .bind(token)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    let root = sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE id = ? AND trashed_at IS NULL"
    ))
    .bind(row.2)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    Ok(ValidLink {
        token: row.0,
        password_hash: row.1,
        root,
    })
}

/// The link, if it has no password or the unlock cookie is valid; else 401.
pub async fn open_link(state: &AppState, jar: &CookieJar, token: &str) -> Result<ValidLink> {
    let link = find_link(state, token).await?;
    if link.password_hash.is_some() {
        let ok = jar.get(&unlock_cookie_name(token)).is_some_and(|c| {
            crate::verify_signature(&state.cfg.secret, &unlock_message(&link), c.value())
        });
        if !ok {
            return Err(AppError::Unauthorized);
        }
    }
    Ok(link)
}

/// An item inside the shared tree (or the shared item itself).
pub async fn link_item(state: &AppState, link: &ValidLink, id: i64) -> Result<Entry> {
    if !files::is_within(&state.db, id, link.root.id).await? {
        return Err(AppError::NotFound);
    }
    sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE id = ? AND trashed_at IS NULL"
    ))
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)
}

#[derive(Serialize)]
struct PublicInfo {
    password_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<Entry>,
}

async fn public_info(
    State(state): State<AppState>,
    jar: CookieJar,
    Path(token): Path<String>,
) -> Result<Json<PublicInfo>> {
    match open_link(&state, &jar, &token).await {
        Ok(link) => Ok(Json(PublicInfo {
            password_required: false,
            item: Some(link.root),
        })),
        Err(AppError::Unauthorized) => Ok(Json(PublicInfo {
            password_required: true,
            item: None,
        })),
        Err(e) => Err(e),
    }
}

#[derive(Deserialize)]
struct Unlock {
    password: String,
}

async fn unlock(
    State(state): State<AppState>,
    jar: CookieJar,
    Path(token): Path<String>,
    Json(body): Json<Unlock>,
) -> Result<CookieJar> {
    let link = find_link(&state, &token).await?;
    let Some(hash) = &link.password_hash else {
        return Ok(jar);
    };
    let key = format!("link:{token}");
    auth::check_limit(&state, &key)?;
    if !auth::verify_password(&body.password, hash).await {
        auth::record_failure(&state, &key);
        return Err(bad("wrong password"));
    }
    auth::clear_failures(&state, &key);
    let cookie = Cookie::build((
        unlock_cookie_name(&token),
        crate::sign(&state.cfg.secret, &unlock_message(&link)),
    ))
    .path(format!("/api/public/{token}"))
    .http_only(true)
    .same_site(SameSite::Lax)
    .secure(state.cfg.secure_cookies)
    .max_age(time::Duration::days(1));
    Ok(jar.add(cookie))
}

#[derive(Deserialize)]
struct PublicListQuery {
    parent: Option<i64>,
}

async fn public_list(
    State(state): State<AppState>,
    jar: CookieJar,
    Path(token): Path<String>,
    Query(q): Query<PublicListQuery>,
) -> Result<Json<Vec<Entry>>> {
    let link = open_link(&state, &jar, &token).await?;
    let folder = link_item(&state, &link, q.parent.unwrap_or(link.root.id)).await?;
    if !folder.is_dir {
        return Err(bad("not a folder"));
    }
    Ok(Json(
        sqlx::query_as(concat!(
            "SELECT ",
            cols!(),
            " FROM files WHERE parent_id = ? AND trashed_at IS NULL"
        ))
        .bind(folder.id)
        .fetch_all(&state.db)
        .await?,
    ))
}

async fn public_content(
    State(state): State<AppState>,
    jar: CookieJar,
    Path((token, id)): Path<(String, i64)>,
    Query(q): Query<ContentQuery>,
    req: Request,
) -> Result<Response> {
    let link = open_link(&state, &jar, &token).await?;
    let entry = link_item(&state, &link, id).await?;
    files::serve_entry(&state.cfg, &entry, q.download, req).await
}

async fn public_thumbnail(
    State(state): State<AppState>,
    jar: CookieJar,
    Path((token, id)): Path<(String, i64)>,
) -> Result<Response> {
    let link = open_link(&state, &jar, &token).await?;
    let entry = link_item(&state, &link, id).await?;
    files::serve_thumbnail(&state.cfg, &entry).await
}

#[cfg(test)]
mod tests {
    use crate::files::tests::{folder, upload};
    use crate::testing::TestApp;
    use axum::http::StatusCode;
    use serde_json::json;

    #[tokio::test]
    async fn share_link_with_password_and_folder_scope() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let shared = folder(&app, &admin, None, "Shared").await;
        let inner = upload(&app, &admin, Some(shared), "in.txt", b"inside").await["id"]
            .as_i64()
            .unwrap();
        let outer = upload(&app, &admin, None, "out.txt", b"outside").await["id"]
            .as_i64()
            .unwrap();

        let link = app
            .req(
                "POST",
                &format!("/api/files/{shared}/links"),
                Some(&admin),
                Some(json!({"password": "s3cret"})),
            )
            .await
            .json();
        let token = link["token"].as_str().unwrap();
        assert_eq!(link["has_password"], true);

        // Locked until the password is entered.
        let info = app
            .req("GET", &format!("/api/public/{token}"), None, None)
            .await
            .json();
        assert_eq!(info["password_required"], true);
        assert_eq!(
            app.req("GET", &format!("/api/public/{token}/files"), None, None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        let wrong = app
            .req(
                "POST",
                &format!("/api/public/{token}/unlock"),
                None,
                Some(json!({"password": "nope"})),
            )
            .await;
        assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
        let ok = app
            .req(
                "POST",
                &format!("/api/public/{token}/unlock"),
                None,
                Some(json!({"password": "s3cret"})),
            )
            .await;
        let cookie = ok.cookie();

        let files = app
            .req(
                "GET",
                &format!("/api/public/{token}/files"),
                Some(&cookie),
                None,
            )
            .await
            .json();
        assert_eq!(files[0]["name"], "in.txt");
        let body = app
            .req(
                "GET",
                &format!("/api/public/{token}/files/{inner}/content"),
                Some(&cookie),
                None,
            )
            .await
            .body;
        assert_eq!(body, b"inside");
        // Files outside the shared folder are not reachable through the link.
        let res = app
            .req(
                "GET",
                &format!("/api/public/{token}/files/{outer}/content"),
                Some(&cookie),
                None,
            )
            .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND);

        // Deleting the link revokes access.
        let id = link["id"].as_i64().unwrap();
        app.req("DELETE", &format!("/api/links/{id}"), Some(&admin), None)
            .await;
        assert_eq!(
            app.req("GET", &format!("/api/public/{token}"), None, None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn expired_links_are_gone() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let f = upload(&app, &admin, None, "a.txt", b"x").await["id"]
            .as_i64()
            .unwrap();
        let past = app
            .req(
                "POST",
                &format!("/api/files/{f}/links"),
                Some(&admin),
                Some(json!({"expires_at": 1})),
            )
            .await;
        assert_eq!(past.status, StatusCode::BAD_REQUEST);
        let link = app
            .req(
                "POST",
                &format!("/api/files/{f}/links"),
                Some(&admin),
                Some(json!({})),
            )
            .await
            .json();
        let token = link["token"].as_str().unwrap();
        sqlx::query("UPDATE share_links SET expires_at = unixepoch() - 1")
            .execute(&app.state.db)
            .await
            .unwrap();
        assert_eq!(
            app.req("GET", &format!("/api/public/{token}"), None, None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn sharing_with_a_user_is_read_only() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;
        let docs = folder(&app, &admin, None, "Docs").await;
        let sub = folder(&app, &admin, Some(docs), "Sub").await;
        let f = upload(&app, &admin, Some(sub), "a.txt", b"hello").await["id"]
            .as_i64()
            .unwrap();

        let res = app
            .req(
                "POST",
                &format!("/api/files/{docs}/shares"),
                Some(&admin),
                Some(json!({"username": "bob"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK);

        let shared = app.req("GET", "/api/shared", Some(&bob), None).await.json();
        assert_eq!(shared[0]["name"], "Docs");
        assert_eq!(shared[0]["owner"], "admin");
        assert_eq!(
            app.req("GET", &format!("/api/files/{f}/content"), Some(&bob), None)
                .await
                .body,
            b"hello"
        );
        // Breadcrumbs start at the shared folder.
        let info = app
            .req("GET", &format!("/api/files/{f}"), Some(&bob), None)
            .await
            .json();
        assert_eq!(info["owned"], false);
        assert_eq!(
            info["path"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["Docs", "Sub"]
        );
        // Read-only: no rename, delete or upload.
        assert_eq!(
            app.req(
                "PATCH",
                &format!("/api/files/{f}"),
                Some(&bob),
                Some(json!({"name": "x"}))
            )
            .await
            .status,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            app.req("DELETE", &format!("/api/files/{f}"), Some(&bob), None)
                .await
                .status,
            StatusCode::FORBIDDEN
        );

        let bob_id = res.json()["user_id"].as_i64().unwrap();
        app.req(
            "DELETE",
            &format!("/api/files/{docs}/shares/{bob_id}"),
            Some(&admin),
            None,
        )
        .await;
        assert_eq!(
            app.req("GET", &format!("/api/files/{f}/content"), Some(&bob), None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn editors_can_change_contents_but_not_the_share_itself() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;
        let docs = folder(&app, &admin, None, "Docs").await;
        let url = format!("/api/files/{docs}/shares");
        let share = |can_edit: bool| {
            app.req(
                "POST",
                &url,
                Some(&admin),
                Some(json!({"username": "bob", "can_edit": can_edit})),
            )
        };
        assert_eq!(share(true).await.status, StatusCode::OK);
        let listed = app
            .req(
                "GET",
                &format!("/api/files/{docs}/shares"),
                Some(&admin),
                None,
            )
            .await
            .json();
        assert_eq!(listed[0]["can_edit"], true);
        assert_eq!(
            app.req("GET", &format!("/api/files/{docs}"), Some(&bob), None)
                .await
                .json()["access"],
            "edit"
        );

        // Bob uploads and creates a folder: both belong to the folder owner.
        let f = upload(&app, &bob, Some(docs), "b.txt", b"from bob").await;
        assert_eq!(f["owner_id"], admin_id(&app, &admin).await);
        let f = f["id"].as_i64().unwrap();
        let sub = folder(&app, &bob, Some(docs), "Sub").await;
        let ok = |r: crate::testing::Res| assert_eq!(r.status, StatusCode::OK);
        ok(app
            .req(
                "PATCH",
                &format!("/api/files/{f}"),
                Some(&bob),
                Some(json!({"name": "c.txt", "parent_id": sub})),
            )
            .await);
        // Moving out of the shared folder into his own drive is refused.
        assert_eq!(
            app.req(
                "PATCH",
                &format!("/api/files/{f}"),
                Some(&bob),
                Some(json!({"parent_id": null}))
            )
            .await
            .status,
            StatusCode::BAD_REQUEST
        );
        // The shared folder itself can't be renamed or trashed by Bob.
        assert_eq!(
            app.req("DELETE", &format!("/api/files/{docs}"), Some(&bob), None)
                .await
                .status,
            StatusCode::FORBIDDEN
        );
        ok(app
            .req("DELETE", &format!("/api/files/{f}"), Some(&bob), None)
            .await);
        // Trashed items land in the owner's trash.
        let trash = app
            .req("GET", "/api/trash", Some(&admin), None)
            .await
            .json();
        assert_eq!(trash[0]["name"], "c.txt");

        // Downgrading to viewer takes write access away.
        ok(share(false).await);
        assert_eq!(
            app.req(
                "POST",
                "/api/folders",
                Some(&bob),
                Some(json!({"name": "X", "parent_id": docs}))
            )
            .await
            .status,
            StatusCode::FORBIDDEN
        );
    }

    async fn admin_id(app: &TestApp, admin: &str) -> i64 {
        app.req("GET", "/api/auth/me", Some(admin), None)
            .await
            .json()["id"]
            .as_i64()
            .unwrap()
    }
}

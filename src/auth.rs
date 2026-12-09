//! Login, sessions, first-run setup and user management (#2, #3, #4).

use std::time::{Duration, Instant};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::request::Parts,
    routing::{get, post, put},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::{
    AppState,
    error::{AppError, Result, bad},
    random_token, sha256,
};

const SESSION_COOKIE: &str = "drivn_session";
const SESSION_DAYS: i64 = 30;
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(15 * 60);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/auth/password", put(change_own_password))
        .route("/api/setup", get(setup_status).post(setup))
        .route("/api/users", get(list_users).post(create_user))
        .route("/api/users/{id}", axum::routing::delete(delete_user))
        .route("/api/users/{id}/password", put(reset_password))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
}

/// Extractor: the logged-in user, or 401.
impl FromRequestParts<AppState> for User {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).ok_or(AppError::Unauthorized)?;
        sqlx::query_as(
            "SELECT u.id, u.username, u.is_admin FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ? AND s.expires_at > unixepoch()",
        )
        .bind(sha256(token.value().as_bytes()))
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)
    }
}

/// Extractor: the logged-in user if they are an admin, else 401/403.
pub struct Admin(pub User);

impl FromRequestParts<AppState> for Admin {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        let user = User::from_request_parts(parts, state).await?;
        if !user.is_admin {
            return Err(AppError::Forbidden);
        }
        Ok(Admin(user))
    }
}

pub async fn hash_password(password: &str) -> Result<String> {
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|h| h.to_string())
            .map_err(|e| AppError::Internal(e.to_string()))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

pub async fn verify_password(password: &str, hash: &str) -> bool {
    let (password, hash) = (password.to_owned(), hash.to_owned());
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
}

/// Returns Err(TooManyRequests) while `key` is locked out.
pub fn check_limit(state: &AppState, key: &str) -> Result<()> {
    let mut map = state.limiter.lock().unwrap();
    if let Some((count, since)) = map.get(key) {
        if since.elapsed() > LOCKOUT {
            map.remove(key);
        } else if *count >= MAX_FAILURES {
            return Err(AppError::TooManyRequests);
        }
    }
    Ok(())
}

pub fn record_failure(state: &AppState, key: &str) {
    let mut map = state.limiter.lock().unwrap();
    // shortcut: map is never pruned except on access; fine for a self-hosted instance, add a sweep if it ever grows.
    let entry = map.entry(key.to_owned()).or_insert((0, Instant::now()));
    entry.0 += 1;
}

pub fn clear_failures(state: &AppState, key: &str) {
    state.limiter.lock().unwrap().remove(key);
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

fn validate_username(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(bad("username must be 1-64 characters"));
    }
    Ok(name)
}

fn validate_password(pw: &str) -> Result<()> {
    if pw.chars().count() < 8 {
        return Err(bad("password must be at least 8 characters"));
    }
    if pw.len() > 1024 {
        return Err(bad("password is too long"));
    }
    Ok(())
}

async fn start_session(state: &AppState, jar: CookieJar, user_id: i64) -> Result<CookieJar> {
    let token = random_token();
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, unixepoch() + ?)",
    )
    .bind(sha256(token.as_bytes()))
    .bind(user_id)
    .bind(SESSION_DAYS * 86400)
    .execute(&state.db)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE expires_at <= unixepoch()")
        .execute(&state.db)
        .await?;
    let cookie = Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.cfg.secure_cookies)
        .max_age(time_days(SESSION_DAYS));
    Ok(jar.add(cookie))
}

fn time_days(days: i64) -> time::Duration {
    time::Duration::days(days)
}

async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(c): Json<Credentials>,
) -> Result<(CookieJar, Json<User>)> {
    let key = format!("login:{}", c.username.trim().to_lowercase());
    check_limit(&state, &key)?;
    let row: Option<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT id, username, password_hash, is_admin FROM users WHERE username = ?",
    )
    .bind(c.username.trim())
    .fetch_optional(&state.db)
    .await?;
    // Verify against a dummy hash for unknown users so timing doesn't reveal which usernames exist.
    static DUMMY: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    let dummy = DUMMY
        .get_or_try_init(|| async { hash_password(&random_token()).await })
        .await?;
    let hash = row.as_ref().map_or(dummy.as_str(), |r| r.2.as_str());
    let ok = verify_password(&c.password, hash).await;
    let Some((id, username, _, is_admin)) = row.filter(|_| ok) else {
        record_failure(&state, &key);
        return Err(AppError::BadRequest("wrong username or password".into()));
    };
    clear_failures(&state, &key);
    let jar = start_session(&state, jar, id).await?;
    Ok((
        jar,
        Json(User {
            id,
            username,
            is_admin,
        }),
    ))
}

async fn logout(State(state): State<AppState>, jar: CookieJar) -> Result<CookieJar> {
    if let Some(c) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(sha256(c.value().as_bytes()))
            .execute(&state.db)
            .await?;
    }
    Ok(jar.remove(Cookie::build(SESSION_COOKIE).path("/")))
}

async fn me(user: User) -> Json<User> {
    Json(user)
}

#[derive(Deserialize)]
struct ChangePassword {
    current: String,
    new: String,
}

async fn change_own_password(
    State(state): State<AppState>,
    user: User,
    Json(body): Json<ChangePassword>,
) -> Result<()> {
    validate_password(&body.new)?;
    let key = format!("password:{}", user.id);
    check_limit(&state, &key)?;
    let (hash,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    if !verify_password(&body.current, &hash).await {
        record_failure(&state, &key);
        return Err(bad("current password is wrong"));
    }
    clear_failures(&state, &key);
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash_password(&body.new).await?)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(())
}

async fn user_count(db: &SqlitePool) -> Result<i64> {
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(db)
        .await?;
    Ok(n)
}

async fn setup_status(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    Ok(Json(
        serde_json::json!({ "needed": user_count(&state.db).await? == 0 }),
    ))
}

/// Creates the first admin; does nothing if any user exists. Returns the new id.
async fn insert_first_admin(
    db: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<Option<i64>> {
    let hash = hash_password(password).await?;
    // Single statement so two concurrent setups can't both succeed.
    let res = sqlx::query(
        "INSERT INTO users (username, password_hash, is_admin)
         SELECT ?, ?, 1 WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(username)
    .bind(hash)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

async fn setup(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(c): Json<Credentials>,
) -> Result<(CookieJar, Json<User>)> {
    let username = validate_username(&c.username)?;
    validate_password(&c.password)?;
    let id = insert_first_admin(&state.db, username, &c.password)
        .await?
        .ok_or(AppError::Forbidden)?;
    // Server folders (DRIVN_MOUNTS) belong to the first admin, who exists only now.
    if let Err(e) = crate::mounts::ensure_roots(&state).await {
        eprintln!("mounting server folders failed: {e:?}");
    }
    let jar = start_session(&state, jar, id).await?;
    Ok((
        jar,
        Json(User {
            id,
            username: username.into(),
            is_admin: true,
        }),
    ))
}

/// Creates the first admin from DRIVN_ADMIN_USER / DRIVN_ADMIN_PASSWORD for headless setups.
pub async fn bootstrap_admin(
    db: &SqlitePool,
    user: Option<String>,
    password: Option<String>,
) -> Result<()> {
    if let (Some(user), Some(password)) = (user, password) {
        let username = validate_username(&user)?;
        validate_password(&password)?;
        if insert_first_admin(db, username, &password).await?.is_some() {
            println!("created admin user '{username}' from environment");
        }
    }
    Ok(())
}

async fn list_users(State(state): State<AppState>, _: Admin) -> Result<Json<Vec<User>>> {
    Ok(Json(
        sqlx::query_as("SELECT id, username, is_admin FROM users ORDER BY username")
            .fetch_all(&state.db)
            .await?,
    ))
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
}

async fn create_user(
    State(state): State<AppState>,
    _: Admin,
    Json(body): Json<NewUser>,
) -> Result<Json<User>> {
    let username = validate_username(&body.username)?;
    validate_password(&body.password)?;
    let res = sqlx::query("INSERT INTO users (username, password_hash, is_admin) VALUES (?, ?, ?)")
        .bind(username)
        .bind(hash_password(&body.password).await?)
        .bind(body.is_admin)
        .execute(&state.db)
        .await
        .map_err(|e| match AppError::from(e) {
            AppError::Conflict(_) => AppError::Conflict("username is taken".into()),
            other => other,
        })?;
    Ok(Json(User {
        id: res.last_insert_rowid(),
        username: username.into(),
        is_admin: body.is_admin,
    }))
}

async fn delete_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
) -> Result<()> {
    if id == admin.id {
        return Err(bad("you cannot delete your own account"));
    }
    let file_ids: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM files WHERE owner_id = ? AND is_dir = 0")
            .bind(id)
            .fetch_all(&state.db)
            .await?;
    let res = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    // Rows are gone (cascade); now remove the contents from disk.
    for (fid,) in file_ids {
        crate::files::remove_blob(&state.cfg, fid).await;
    }
    Ok(())
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

async fn reset_password(
    State(state): State<AppState>,
    _: Admin,
    Path(id): Path<i64>,
    Json(body): Json<NewPassword>,
) -> Result<()> {
    validate_password(&body.password)?;
    let res = sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash_password(&body.password).await?)
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    // Log the user out everywhere.
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::http::StatusCode;
    use serde_json::json;

    #[tokio::test]
    async fn setup_login_logout_flow() {
        let app = TestApp::new().await;
        assert_eq!(
            app.req("GET", "/api/setup", None, None).await.json()["needed"],
            true
        );
        assert_eq!(
            app.req("GET", "/api/auth/me", None, None).await.status,
            StatusCode::UNAUTHORIZED
        );

        let admin = app.admin().await;
        assert_eq!(
            app.req("GET", "/api/setup", None, None).await.json()["needed"],
            false
        );
        // Setup cannot run twice.
        let again = app
            .req(
                "POST",
                "/api/setup",
                None,
                Some(json!({"username": "evil", "password": "password123"})),
            )
            .await;
        assert_eq!(again.status, StatusCode::FORBIDDEN);

        let me = app.req("GET", "/api/auth/me", Some(&admin), None).await;
        assert_eq!(me.json()["username"], "admin");
        assert_eq!(me.json()["is_admin"], true);

        app.req("POST", "/api/auth/logout", Some(&admin), None)
            .await;
        assert_eq!(
            app.req("GET", "/api/auth/me", Some(&admin), None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn wrong_password_is_rejected_and_rate_limited() {
        let app = TestApp::new().await;
        app.admin().await;
        let wrong = json!({"username": "admin", "password": "wrong-password"});
        for _ in 0..5 {
            let res = app
                .req("POST", "/api/auth/login", None, Some(wrong.clone()))
                .await;
            assert_eq!(res.status, StatusCode::BAD_REQUEST);
        }
        // Locked out now, even with the right password.
        let right = json!({"username": "admin", "password": "password123"});
        let res = app.req("POST", "/api/auth/login", None, Some(right)).await;
        assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn user_management_requires_admin() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;

        assert_eq!(
            app.req("GET", "/api/users", Some(&bob), None).await.status,
            StatusCode::FORBIDDEN
        );
        let users = app
            .req("GET", "/api/users", Some(&admin), None)
            .await
            .json();
        assert_eq!(users.as_array().unwrap().len(), 2);

        // Duplicate usernames are rejected case-insensitively.
        let dup = app
            .req(
                "POST",
                "/api/users",
                Some(&admin),
                Some(json!({"username": "BOB", "password": "password123"})),
            )
            .await;
        assert_eq!(dup.status, StatusCode::CONFLICT);

        // Password reset logs bob out.
        let bob_id = users
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == "bob")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let res = app
            .req(
                "PUT",
                &format!("/api/users/{bob_id}/password"),
                Some(&admin),
                Some(json!({"password": "newpassword1"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(
            app.req("GET", "/api/auth/me", Some(&bob), None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );

        // Admin can't delete themselves, but can delete bob.
        let admin_id = app
            .req("GET", "/api/auth/me", Some(&admin), None)
            .await
            .json()["id"]
            .as_i64()
            .unwrap();
        assert_eq!(
            app.req(
                "DELETE",
                &format!("/api/users/{admin_id}"),
                Some(&admin),
                None
            )
            .await
            .status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.req(
                "DELETE",
                &format!("/api/users/{bob_id}"),
                Some(&admin),
                None
            )
            .await
            .status,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn change_own_password_checks_current() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let res = app
            .req(
                "PUT",
                "/api/auth/password",
                Some(&admin),
                Some(json!({"current": "nope-nope", "new": "newpassword1"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST);
        let res = app
            .req(
                "PUT",
                "/api/auth/password",
                Some(&admin),
                Some(json!({"current": "password123", "new": "newpassword1"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK);
        let login = app
            .req(
                "POST",
                "/api/auth/login",
                None,
                Some(json!({"username": "admin", "password": "newpassword1"})),
            )
            .await;
        assert_eq!(login.status, StatusCode::OK);
    }
}

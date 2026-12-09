/// Column list for `files::Entry`, usable inside `concat!` so SQL stays a static string.
macro_rules! cols {
    () => {
        "id, owner_id, parent_id, name, is_dir, size, mime, created_at, modified_at, disk_path, mount, read_only"
    };
}

/// Recursive CTE `sub(id)`: the item `?1` and all its descendants.
macro_rules! subtree {
    () => {
        "WITH RECURSIVE sub(id) AS (SELECT ?1 UNION ALL SELECT f.id FROM files f JOIN sub ON f.parent_id = sub.id) "
    };
}

/// Top-level trashed items of owner `?`: trashed, and the parent wasn't trashed in the same operation.
macro_rules! trash_roots {
    () => {
        "SELECT f.id, f.owner_id, f.parent_id, f.name, f.is_dir, f.size, f.mime, f.created_at,
                f.modified_at, f.disk_path, f.mount, f.read_only, f.trashed_at
         FROM files f LEFT JOIN files p ON p.id = f.parent_id
         WHERE f.owner_id = ? AND f.trashed_at IS NOT NULL
           AND (p.id IS NULL OR p.trashed_at IS NULL OR p.trashed_at != f.trashed_at)"
    };
}

mod archive;
mod auth;
mod db;
mod error;
mod files;
mod mounts;
mod shares;
mod wopi;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    Router,
    extract::State,
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use hmac::{KeyInit, Mac};
use rust_embed::Embed;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

/// The SvelteKit build output, embedded into the binary at compile time.
#[derive(Embed)]
#[folder = "web/build/"]
struct Assets;

pub struct Config {
    pub data_dir: PathBuf,
    pub secure_cookies: bool,
    /// Max upload size in bytes, None = unlimited.
    pub max_upload: Option<u64>,
    /// Key for signing share-link cookies and WOPI tokens, persisted in the data dir.
    pub secret: Vec<u8>,
    /// Base URL of Collabora/OnlyOffice as reachable from Drivn, None = office disabled.
    pub office_url: Option<String>,
    /// Base URL of the office server as reachable from browsers, if different from `office_url`.
    pub office_public_url: Option<String>,
    /// Base URL of Drivn as reachable from the office server.
    pub wopi_base_url: String,
    /// Server folders shown in the drive (DRIVN_MOUNTS).
    pub mounts: Vec<mounts::Mount>,
}

impl Config {
    pub fn blob_path(&self, file_id: i64) -> PathBuf {
        self.data_dir.join("files").join(file_id.to_string())
    }
    pub fn thumb_path(&self, file_id: i64) -> PathBuf {
        self.data_dir.join("thumbs").join(format!("{file_id}.jpg"))
    }
    pub fn upload_path(&self, upload_id: &str) -> PathBuf {
        self.data_dir.join("uploads").join(upload_id)
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Arc<Config>,
    /// Failed login attempts per key: (count, first failure).
    pub limiter: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
    /// Uploads currently receiving a chunk, to reject concurrent writes to the same upload.
    pub active_uploads: Arc<Mutex<HashSet<String>>>,
    pub office: Arc<wopi::Office>,
}

pub fn random_token() -> String {
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).expect("OS random number generator unavailable");
    hex::encode(buf)
}

pub fn sha256(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

pub fn sign(secret: &[u8], msg: &str) -> String {
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret).expect("any key length works");
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn verify_signature(secret: &[u8], msg: &str, sig_hex: &str) -> bool {
    let Ok(sig) = hex::decode(sig_hex) else {
        return false;
    };
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret).expect("any key length works");
    mac.update(msg.as_bytes());
    mac.verify_slice(&sig).is_ok()
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .merge(archive::routes())
        .merge(auth::routes())
        .merge(files::routes())
        .merge(shares::routes())
        .merge(wopi::routes())
        .fallback(static_handler)
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> StatusCode {
    match sqlx::query("SELECT 1").execute(&state.db).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") || path.starts_with("wopi/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Unknown paths get index.html so the SPA's client-side router can handle them.
    let (path, file) = match Assets::get(path) {
        Some(file) => (path, file),
        None => match Assets::get("index.html") {
            Some(file) => ("index.html", file),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    // Hashed build assets never change; index.html must always be revalidated.
    let cache = if path.starts_with("_app/immutable/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, mime.as_ref()),
            (header::CACHE_CONTROL, cache),
        ],
        file.data,
    )
        .into_response()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn load_secret(data_dir: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let path = data_dir.join("secret");
    match std::fs::read(&path) {
        Ok(s) if s.len() >= 32 => Ok(s),
        _ => {
            let mut s = vec![0u8; 32];
            getrandom::fill(&mut s).expect("OS random number generator unavailable");
            std::fs::write(&path, &s)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(s)
        }
    }
}

/// HTTPS for the office discovery request uses rustls with the small `ring` backend.
// shortcut: ring has no post-quantum key exchange; switch to aws-lc-rs once it builds easily on musl.
#[allow(deprecated)]
fn install_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

async fn build_state(
    data_dir: PathBuf,
    office_url: Option<String>,
    mounts: Vec<mounts::Mount>,
) -> AppState {
    install_tls();
    for sub in ["", "files", "thumbs", "uploads"] {
        let dir = data_dir.join(sub);
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|e| panic!("failed to create {}: {e}", dir.display()));
    }
    let db = db::open(&data_dir.join("drivn.db"))
        .await
        .unwrap_or_else(|e| panic!("failed to open database: {e}"));
    let secret = load_secret(&data_dir).unwrap_or_else(|e| panic!("failed to load secret: {e}"));
    let public_url = env("DRIVN_PUBLIC_URL");
    let cfg = Config {
        secure_cookies: public_url
            .as_deref()
            .is_some_and(|u| u.starts_with("https://")),
        max_upload: env("DRIVN_MAX_UPLOAD_MB").map(|v| {
            v.parse::<u64>()
                .expect("DRIVN_MAX_UPLOAD_MB must be a number")
                * 1024
                * 1024
        }),
        wopi_base_url: env("DRIVN_WOPI_BASE_URL")
            .or(public_url)
            .unwrap_or_else(|| "http://localhost:8080".into())
            .trim_end_matches('/')
            .into(),
        office_url: office_url.map(|u| u.trim_end_matches('/').into()),
        office_public_url: env("DRIVN_OFFICE_PUBLIC_URL").map(|u| u.trim_end_matches('/').into()),
        data_dir,
        secret,
        mounts,
    };
    AppState {
        db,
        office: Arc::new(wopi::Office::default()),
        cfg: Arc::new(cfg),
        limiter: Default::default(),
        active_uploads: Default::default(),
    }
}

#[tokio::main]
async fn main() {
    let addr = env("DRIVN_ADDR").unwrap_or_else(|| "0.0.0.0:8080".into());
    let data_dir = PathBuf::from(env("DRIVN_DATA_DIR").unwrap_or_else(|| "data".into()));
    let mounts = mounts::parse(&env("DRIVN_MOUNTS").unwrap_or_default())
        .unwrap_or_else(|e| panic!("invalid DRIVN_MOUNTS: {e}"));
    let state = build_state(data_dir, env("DRIVN_OFFICE_URL"), mounts).await;

    auth::bootstrap_admin(
        &state.db,
        env("DRIVN_ADMIN_USER"),
        env("DRIVN_ADMIN_PASSWORD"),
    )
    .await
    .unwrap_or_else(|e| panic!("failed to create admin from env: {e:?}"));
    mounts::spawn_scanner(state.clone());
    files::cleanup_stale_uploads(&state)
        .await
        .unwrap_or_else(|e| eprintln!("upload cleanup failed: {e:?}"));

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    println!(
        "Drivn listening on http://{addr}, data in {}",
        state.cfg.data_dir.display()
    );
    axum::serve(listener, app(state))
        .await
        .expect("server error");
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
    use tower::ServiceExt;

    pub struct TestApp {
        pub state: AppState,
        pub dir: PathBuf,
    }

    impl Drop for TestApp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub struct Res {
        pub status: StatusCode,
        pub headers: axum::http::HeaderMap,
        pub body: Vec<u8>,
    }

    impl Res {
        pub fn json(&self) -> serde_json::Value {
            serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
        }
        /// The session cookie set by this response, as a Cookie header value.
        pub fn cookie(&self) -> String {
            let c = self.headers[header::SET_COOKIE].to_str().unwrap();
            c.split(';').next().unwrap().to_string()
        }
    }

    impl TestApp {
        pub async fn new() -> Self {
            Self::with_office(None).await
        }

        pub async fn with_office(office_url: Option<String>) -> Self {
            let dir = std::env::temp_dir().join(format!("drivn-test-{}", random_token()));
            let state = build_state(dir.clone(), office_url, Vec::new()).await;
            Self { state, dir }
        }

        pub async fn with_mounts(mounts: Vec<crate::mounts::Mount>) -> Self {
            let dir = std::env::temp_dir().join(format!("drivn-test-{}", random_token()));
            let state = build_state(dir.clone(), None, mounts).await;
            Self { state, dir }
        }

        pub async fn send(&self, req: Request<Body>) -> Res {
            let res = app(self.state.clone()).oneshot(req).await.unwrap();
            let status = res.status();
            let headers = res.headers().clone();
            let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec();
            Res {
                status,
                headers,
                body,
            }
        }

        pub async fn req(
            &self,
            method: &str,
            path: &str,
            cookie: Option<&str>,
            json: Option<serde_json::Value>,
        ) -> Res {
            let mut b = Request::builder().method(method).uri(path);
            if let Some(c) = cookie {
                b = b.header(header::COOKIE, c);
            }
            let body = match json {
                Some(j) => {
                    b = b.header(header::CONTENT_TYPE, "application/json");
                    Body::from(j.to_string())
                }
                None => Body::empty(),
            };
            self.send(b.body(body).unwrap()).await
        }

        /// Runs first-run setup and returns the admin's session cookie.
        pub async fn admin(&self) -> String {
            let res = self
                .req(
                    "POST",
                    "/api/setup",
                    None,
                    Some(serde_json::json!({"username": "admin", "password": "password123"})),
                )
                .await;
            assert_eq!(res.status, StatusCode::OK, "{:?}", res.json());
            res.cookie()
        }

        /// Creates a regular user via the admin and returns their session cookie.
        pub async fn user(&self, admin: &str, name: &str) -> String {
            let res = self
                .req(
                    "POST",
                    "/api/users",
                    Some(admin),
                    Some(serde_json::json!({"username": name, "password": "password123"})),
                )
                .await;
            assert_eq!(res.status, StatusCode::OK, "{:?}", res.json());
            let res = self
                .req(
                    "POST",
                    "/api/auth/login",
                    None,
                    Some(serde_json::json!({"username": name, "password": "password123"})),
                )
                .await;
            assert_eq!(res.status, StatusCode::OK);
            res.cookie()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestApp;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn health_and_spa_fallback() {
        let app = TestApp::new().await;
        assert_eq!(
            app.req("GET", "/api/health", None, None).await.status,
            StatusCode::OK
        );
        assert_eq!(
            app.req("GET", "/api/nope", None, None).await.status,
            StatusCode::NOT_FOUND
        );
        let res = app.req("GET", "/some/folder", None, None).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.headers["content-type"], "text/html");
    }

    #[test]
    fn signatures_verify() {
        let sig = super::sign(b"key", "msg");
        assert!(super::verify_signature(b"key", "msg", &sig));
        assert!(!super::verify_signature(b"key", "other", &sig));
        assert!(!super::verify_signature(b"other", "msg", &sig));
    }
}

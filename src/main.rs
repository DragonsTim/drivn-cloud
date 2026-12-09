mod db;

use std::path::PathBuf;

use axum::{
    Router,
    extract::State,
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rust_embed::Embed;
use sqlx::SqlitePool;

/// The SvelteKit build output, embedded into the binary at compile time.
#[derive(Embed)]
#[folder = "web/build/"]
struct Assets;

fn app(db: SqlitePool) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .fallback(static_handler)
        .with_state(db)
}

async fn health(State(db): State<SqlitePool>) -> StatusCode {
    match sqlx::query("SELECT 1").execute(&db).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") {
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
    ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response()
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("DRIVN_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let data_dir = PathBuf::from(std::env::var("DRIVN_DATA_DIR").unwrap_or_else(|_| "data".into()));
    std::fs::create_dir_all(&data_dir)
        .unwrap_or_else(|e| panic!("failed to create data dir {}: {e}", data_dir.display()));
    let db = db::open(&data_dir.join("drivn.db"))
        .await
        .unwrap_or_else(|e| panic!("failed to open database: {e}"));

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    println!(
        "Drivn listening on http://{addr}, data in {}",
        data_dir.display()
    );
    axum::serve(listener, app(db)).await.expect("server error");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn get(path: &str) -> Response {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        app(db)
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn health_is_ok() {
        assert_eq!(get("/api/health").await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_api_route_is_404() {
        assert_eq!(get("/api/nope").await.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn spa_routes_fall_back_to_index_html() {
        let res = get("/some/folder").await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "text/html");
    }
}

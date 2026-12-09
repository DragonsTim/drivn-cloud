//! Optional office editing via WOPI (phase 3). Works with Collabora Online/CODE and
//! ONLYOFFICE Docs, both of which act as WOPI clients with Drivn as the WOPI host.
//!
//! Flow: the web app asks `POST /api/files/{id}/office` for an editor URL and a signed access
//! token, then posts the token to the editor in an iframe. The editor calls back into
//! `/wopi/files/{id}` with that token to read and save the file.
//!
//! Every WOPI request is checked twice: the access token (HMAC, per user and file) and the
//! request's RSA proof signature against the keys in the office server's discovery. The proof
//! shows the request really comes from the configured office server, so a leaked token alone
//! is not enough. Office servers without proof keys are refused.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::StreamExt;
use rsa::{
    BoxedUint, PublicKey,
    pkcs1v15::{Signature, VerifyingKey},
    sha2::Sha256,
    signature::Verifier,
};
use serde::{Deserialize, Serialize};
use tokio::{io::AsyncWriteExt, sync::RwLock};

use crate::{
    AppState,
    auth::User,
    error::{AppError, Result, bad},
    files::{self, Entry},
    now,
};

const TOKEN_TTL: i64 = 10 * 3600;
const LOCK_TTL: Duration = Duration::from_secs(30 * 60);

/// Actions per file extension, e.g. ("docx", "edit") -> urlsrc.
type Actions = HashMap<(String, String), String>;

#[derive(Clone, Default)]
pub struct Discovery {
    actions: Actions,
    /// Current and previous proof key; empty if the office server doesn't sign requests.
    proof_keys: Vec<PublicKey>,
}

#[derive(Default)]
pub struct Office {
    discovery: RwLock<Option<(Discovery, Instant)>>,
    /// file id -> (lock id, acquired)
    locks: Mutex<HashMap<i64, (String, Instant)>>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/office", get(capabilities))
        .route("/api/files/{id}/office", post(open))
        .route(
            "/wopi/files/{id}",
            get(check_file_info).post(file_operation),
        )
        .route("/wopi/files/{id}/contents", get(get_file).post(put_file))
        .layer(axum::middleware::from_fn(log_failures))
}

/// Logs WOPI calls that didn't succeed: the office server only shows users a generic error.
async fn log_failures(req: Request, next: axum::middleware::Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let op = req
        .headers()
        .get("X-WOPI-Override")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let res = next.run(req).await;
    if !res.status().is_success() && path.starts_with("/wopi/") {
        eprintln!("wopi: {method} {path} {op} -> {}", res.status());
    }
    res
}

/// Extracts `<action ext=".." name=".." urlsrc=".."/>` entries from a WOPI discovery document.
pub fn parse_discovery(xml: &str) -> Discovery {
    let mut actions = Actions::new();
    for part in xml.split("<action").skip(1) {
        let tag = format!(" {}", &part[..part.find('>').unwrap_or(part.len())]);
        if let (Some(ext), Some(name), Some(url)) =
            (attr(&tag, "ext"), attr(&tag, "name"), attr(&tag, "urlsrc"))
            && !ext.is_empty()
        {
            actions
                .entry((ext.to_lowercase(), name.to_string()))
                .or_insert_with(|| url.replace("&amp;", "&"));
        }
    }
    let mut proof_keys = Vec::new();
    if let Some(part) = xml.split("<proof-key").nth(1) {
        let tag = format!(" {}", &part[..part.find('>').unwrap_or(part.len())]);
        for (m, e) in [("modulus", "exponent"), ("oldmodulus", "oldexponent")] {
            if let Some(key) = attr(&tag, m)
                .zip(attr(&tag, e))
                .and_then(|(m, e)| rsa_key(m, e))
            {
                proof_keys.push(key);
            }
        }
    }
    Discovery {
        actions,
        proof_keys,
    }
}

fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=\"");
    let start = tag.find(&pat)? + pat.len();
    let len = tag[start..].find('"')?;
    Some(&tag[start..start + len])
}

/// RSA public key from base64 big-endian modulus and exponent, as in WOPI discovery.
fn rsa_key(modulus: &str, exponent: &str) -> Option<PublicKey> {
    let n = BASE64.decode(modulus).ok()?;
    let e = BASE64.decode(exponent).ok()?;
    PublicKey::new(
        BoxedUint::from_be_slice_vartime(&n),
        BoxedUint::from_be_slice_vartime(&e),
    )
    .ok()
}

/// .NET ticks (100 ns since 0001-01-01), the unit of X-WOPI-TimeStamp.
fn ticks_now() -> i64 {
    (now() + 62_135_596_800) * 10_000_000
}

/// Checks X-WOPI-Proof / X-WOPI-ProofOld against the current and old discovery keys.
/// `url` is the full request URL as the office server called it.
fn verify_proof(keys: &[PublicKey], token: &str, url: &str, headers: &HeaderMap, now: i64) -> bool {
    let Ok(ts) = header(headers, "X-WOPI-TimeStamp").parse::<i64>() else {
        return false;
    };
    // Proofs older than 20 minutes are replays.
    if (now - ts).abs() > 20 * 60 * 10_000_000 {
        return false;
    }
    let url = url.to_uppercase();
    let mut msg = Vec::with_capacity(token.len() + url.len() + 20);
    msg.extend((token.len() as u32).to_be_bytes());
    msg.extend(token.as_bytes());
    msg.extend((url.len() as u32).to_be_bytes());
    msg.extend(url.as_bytes());
    msg.extend(8u32.to_be_bytes());
    msg.extend(ts.to_be_bytes());
    let verifies = |key: &PublicKey, sig: &str| {
        let Ok(sig) = BASE64.decode(sig) else {
            return false;
        };
        let Ok(sig) = Signature::try_from(sig.as_slice()) else {
            return false;
        };
        VerifyingKey::<Sha256>::new(key.clone())
            .verify(&msg, &sig)
            .is_ok()
    };
    let (proof, old_proof) = (
        header(headers, "X-WOPI-Proof"),
        header(headers, "X-WOPI-ProofOld"),
    );
    // Accept the current proof with either key, or the old proof with the current key (key rotation).
    keys.iter().any(|k| verifies(k, proof)) || keys.first().is_some_and(|k| verifies(k, old_proof))
}

/// Removes WOPI discovery placeholders like `<ui=UI_LLCC&>` and appends WOPISrc.
pub fn editor_url(urlsrc: &str, wopi_src: &str) -> String {
    let mut out = String::new();
    let mut rest = urlsrc;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = rest[i..].find('>').map_or("", |j| &rest[i + j + 1..]);
    }
    out.push_str(rest);
    if !out.ends_with('?') && !out.ends_with('&') {
        out.push(if out.contains('?') { '&' } else { '?' });
    }
    let encoded: String = wopi_src
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("{out}WOPISrc={encoded}")
}

/// Replaces scheme and host of `url` with `public_base`, e.g. http://collabora:9980/x -> https://office.example/x.
pub fn with_origin(url: &str, public_base: &str) -> String {
    let path_start = url
        .find("://")
        .and_then(|i| url[i + 3..].find('/').map(|j| i + 3 + j))
        .unwrap_or(url.len());
    format!("{public_base}{}", &url[path_start..])
}

/// Cached discovery; refetched after an hour or when `refresh` is set (proof keys rotated).
async fn discovery_with(state: &AppState, refresh: bool) -> Result<Discovery> {
    let Some(base) = &state.cfg.office_url else {
        return Err(AppError::NotFound);
    };
    if let Some((d, at)) = state.office.discovery.read().await.as_ref()
        && !refresh
        && at.elapsed() < Duration::from_secs(3600)
    {
        return Ok(d.clone());
    }
    let xml = reqwest::get(format!("{base}/hosting/discovery"))
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::Unavailable(format!("office server unreachable: {e}")))?
        .text()
        .await
        .map_err(|e| AppError::Unavailable(e.to_string()))?;
    let d = parse_discovery(&xml);
    if d.proof_keys.is_empty() {
        eprintln!(
            "warning: the office server publishes no WOPI proof keys; office editing is refused"
        );
    }
    *state.office.discovery.write().await = Some((d.clone(), Instant::now()));
    Ok(d)
}

async fn discovery(state: &AppState) -> Result<Actions> {
    Ok(discovery_with(state, false).await?.actions)
}

#[derive(Serialize)]
struct Capabilities {
    enabled: bool,
    /// Extension -> available actions ("view", "edit").
    extensions: HashMap<String, Vec<String>>,
}

async fn capabilities(State(state): State<AppState>, _: User) -> Json<Capabilities> {
    let mut extensions: HashMap<String, Vec<String>> = HashMap::new();
    let enabled = match discovery(&state).await {
        Ok(actions) => {
            for (ext, action) in actions.keys() {
                if action == "view" || action == "edit" {
                    extensions
                        .entry(ext.clone())
                        .or_default()
                        .push(action.clone());
                }
            }
            true
        }
        Err(_) => false,
    };
    Json(Capabilities {
        enabled,
        extensions,
    })
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default()
}

/// Token format: `user.file.expiry.write.signature`.
fn make_token(state: &AppState, user_id: i64, file_id: i64, write: bool) -> (String, i64) {
    let exp = now() + TOKEN_TTL;
    let payload = format!("{user_id}.{file_id}.{exp}.{}", write as u8);
    (
        format!("{payload}.{}", crate::sign(&state.cfg.secret, &payload)),
        exp,
    )
}

struct Access {
    user_id: i64,
    write: bool,
}

fn check_token(state: &AppState, token: &str, file_id: i64) -> Result<Access> {
    let (payload, sig) = token.rsplit_once('.').ok_or(AppError::Unauthorized)?;
    if !crate::verify_signature(&state.cfg.secret, payload, sig) {
        return Err(AppError::Unauthorized);
    }
    let parts: Vec<&str> = payload.split('.').collect();
    let [user, file, exp, write] = parts[..] else {
        return Err(AppError::Unauthorized);
    };
    let parse = |s: &str| s.parse::<i64>().map_err(|_| AppError::Unauthorized);
    if parse(file)? != file_id || parse(exp)? < now() {
        return Err(AppError::Unauthorized);
    }
    Ok(Access {
        user_id: parse(user)?,
        write: write == "1",
    })
}

#[derive(Deserialize)]
struct OpenQuery {
    #[serde(default = "default_action")]
    action: String,
}

fn default_action() -> String {
    "edit".into()
}

#[derive(Serialize)]
struct OpenResponse {
    url: String,
    access_token: String,
    /// Expiry in milliseconds since the epoch, as WOPI expects.
    access_token_ttl: i64,
    action: String,
}

async fn open(
    State(state): State<AppState>,
    user: User,
    Path(id): Path<i64>,
    Query(q): Query<OpenQuery>,
) -> Result<Json<OpenResponse>> {
    let item = files::get_access(&state.db, &user, id).await?;
    let entry = item.entry;
    let wants_edit = q.action == "edit" && item.access >= files::Access::Edit;
    let actions = discovery(&state).await?;
    let ext = extension(&entry.name);
    let get = |action: &str| actions.get(&(ext.clone(), action.to_string()));
    let (urlsrc, write) = match (wants_edit, get("edit"), get("view")) {
        (true, Some(url), _) => (url, true),
        (_, _, Some(url)) => (url, false),
        // Collabora lists only "edit" for most formats and opens read-only from UserCanWrite.
        (_, Some(url), None) => (url, false),
        _ => return Err(bad("the office server can't open this file type")),
    };
    let action = if write { "edit" } else { "view" };
    let (token, exp) = make_token(&state, user.id, id, write);
    let wopi_src = format!("{}/wopi/files/{id}", state.cfg.wopi_base_url);
    let mut url = editor_url(urlsrc, &wopi_src);
    if let Some(public) = &state.cfg.office_public_url {
        url = with_origin(&url, public);
    }
    Ok(Json(OpenResponse {
        url,
        access_token: token,
        access_token_ttl: exp * 1000,
        action: action.into(),
    }))
}

#[derive(Deserialize)]
struct TokenQuery {
    access_token: String,
}

async fn wopi_entry(
    state: &AppState,
    id: i64,
    token: &str,
    uri: &Uri,
    headers: &HeaderMap,
) -> Result<(Entry, Access)> {
    let access = check_token(state, token, id)?;
    check_proof(state, token, uri, headers).await?;
    let entry: Entry = sqlx::query_as(concat!(
        "SELECT ",
        cols!(),
        " FROM files WHERE id = ? AND trashed_at IS NULL AND is_dir = 0"
    ))
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    // Re-check permissions: access may have been revoked since the token was issued.
    let user: User = sqlx::query_as("SELECT id, username, is_admin FROM users WHERE id = ?")
        .bind(access.user_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let item = files::get_access(&state.db, &user, id).await?;
    let write = access.write && item.access >= files::Access::Edit;
    Ok((entry, Access { write, ..access }))
}

async fn check_proof(state: &AppState, token: &str, uri: &Uri, headers: &HeaderMap) -> Result<()> {
    let url = format!(
        "{}{}",
        state.cfg.wopi_base_url,
        uri.path_and_query().map_or("", |p| p.as_str())
    );
    let keys = discovery_with(state, false).await?.proof_keys;
    if verify_proof(&keys, token, &url, headers, ticks_now()) {
        return Ok(());
    }
    // The office server may have restarted with new keys: refetch, but at most once a minute
    // so invalid requests can't make Drivn hammer the office server.
    let stale = state
        .office
        .discovery
        .read()
        .await
        .as_ref()
        .is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(60));
    if stale
        && let Ok(d) = discovery_with(state, true).await
        && verify_proof(&d.proof_keys, token, &url, headers, ticks_now())
    {
        return Ok(());
    }
    eprintln!(
        "wopi: rejected request with invalid proof for {}",
        uri.path()
    );
    Err(AppError::Unauthorized)
}

fn version(e: &Entry) -> String {
    format!("{}-{}", e.modified_at, e.size)
}

async fn check_file_info(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<TokenQuery>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>> {
    let (entry, access) = wopi_entry(&state, id, &q.access_token, &uri, &headers).await?;
    let (username,): (String,) = sqlx::query_as("SELECT username FROM users WHERE id = ?")
        .bind(access.user_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(serde_json::json!({
        "BaseFileName": entry.name,
        "Size": entry.size,
        "OwnerId": entry.owner_id.to_string(),
        "UserId": access.user_id.to_string(),
        "UserFriendlyName": username,
        "Version": version(&entry),
        "UserCanWrite": access.write,
        "ReadOnly": !access.write,
        "SupportsUpdate": true,
        "SupportsLocks": true,
        "SupportsGetLock": true,
        "UserCanNotWriteRelative": true,
    })))
}

async fn get_file(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<TokenQuery>,
    req: Request,
) -> Result<Response> {
    let (entry, _) = wopi_entry(&state, id, &q.access_token, req.uri(), req.headers()).await?;
    files::serve_entry(&state.cfg, &entry, false, req).await
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

fn lock_conflict(current: &str) -> Response {
    let mut res = StatusCode::CONFLICT.into_response();
    res.headers_mut().insert(
        "X-WOPI-Lock",
        HeaderValue::from_str(current).unwrap_or(HeaderValue::from_static("")),
    );
    res
}

impl Office {
    fn current_lock(&self, id: i64) -> Option<String> {
        let mut locks = self.locks.lock().unwrap();
        match locks.get(&id) {
            Some((_, at)) if at.elapsed() > LOCK_TTL => {
                locks.remove(&id);
                None
            }
            other => other.map(|(l, _)| l.clone()),
        }
    }
}

async fn file_operation(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<TokenQuery>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response> {
    let (_, access) = wopi_entry(&state, id, &q.access_token, &uri, &headers).await?;
    let op = header(&headers, "X-WOPI-Override");
    let lock = header(&headers, "X-WOPI-Lock").to_string();
    let office = &state.office;
    let current = office.current_lock(id);
    let set = |l: &str| {
        office
            .locks
            .lock()
            .unwrap()
            .insert(id, (l.to_string(), Instant::now()))
    };
    Ok(match op {
        "GET_LOCK" => {
            let mut res = StatusCode::OK.into_response();
            res.headers_mut().insert(
                "X-WOPI-Lock",
                HeaderValue::from_str(current.as_deref().unwrap_or(""))
                    .unwrap_or(HeaderValue::from_static("")),
            );
            res
        }
        "LOCK" | "REFRESH_LOCK" | "UNLOCK" if !access.write => {
            StatusCode::UNAUTHORIZED.into_response()
        }
        "LOCK" => {
            let old = header(&headers, "X-WOPI-OldLock");
            match current.as_deref() {
                // Plain lock, or re-lock with the same id: (re)acquire.
                None if old.is_empty() => {
                    set(&lock);
                    StatusCode::OK.into_response()
                }
                Some(c) if old.is_empty() && c == lock => {
                    set(&lock);
                    StatusCode::OK.into_response()
                }
                // UnlockAndRelock
                Some(c) if !old.is_empty() && c == old => {
                    set(&lock);
                    StatusCode::OK.into_response()
                }
                Some(c) => lock_conflict(c),
                None => lock_conflict(""),
            }
        }
        "REFRESH_LOCK" => match current.as_deref() {
            Some(c) if c == lock => {
                set(&lock);
                StatusCode::OK.into_response()
            }
            c => lock_conflict(c.unwrap_or("")),
        },
        "UNLOCK" => match current.as_deref() {
            Some(c) if c == lock => {
                office.locks.lock().unwrap().remove(&id);
                StatusCode::OK.into_response()
            }
            c => lock_conflict(c.unwrap_or("")),
        },
        _ => StatusCode::NOT_IMPLEMENTED.into_response(),
    })
}

async fn put_file(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<TokenQuery>,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    let (entry, access) = wopi_entry(&state, id, &q.access_token, &uri, &headers).await?;
    if !access.write {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }
    let lock = header(&headers, "X-WOPI-Lock");
    match state.office.current_lock(id) {
        Some(c) if c != lock => return Ok(lock_conflict(&c)),
        // Unlocked files may only be written while still empty (WOPI spec).
        None if entry.size > 0 && !lock.is_empty() => return Ok(lock_conflict("")),
        _ => {}
    }

    // Write to a temp file first, then atomically replace the stored contents.
    let target = state.cfg.content_path(&entry);
    // Temp file next to the target so the final rename is atomic (server folders may be
    // on another filesystem than the data dir).
    let tmp = match &entry.disk_path {
        Some(_) => target.with_file_name(format!(".drivn-{}", crate::random_token())),
        None => state
            .cfg
            .upload_path(&format!("wopi-{}", crate::random_token())),
    };
    let mut file = tokio::io::BufWriter::new(tokio::fs::File::create(&tmp).await?);
    let mut size: i64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(bad(format!("upload interrupted: {e}")));
            }
        };
        size += chunk.len() as i64;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.into_inner().sync_data().await?;
    tokio::fs::rename(&tmp, &target).await?;
    let _ = tokio::fs::remove_file(state.cfg.thumb_path(id)).await;
    let updated: Entry = sqlx::query_as(concat!(
        "UPDATE files SET size = ?, modified_at = unixepoch() WHERE id = ? RETURNING ",
        cols!()
    ))
    .bind(size)
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let mut res = StatusCode::OK.into_response();
    res.headers_mut().insert(
        "X-WOPI-ItemVersion",
        HeaderValue::from_str(&version(&updated)).unwrap(),
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::upload;
    use crate::testing::TestApp;
    use axum::http::Request;

    const DISCOVERY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<wopi-discovery><net-zone name="external-http">
  <app name="writer"><action default="true" ext="docx" name="edit" urlsrc="http://office:9980/browser/abc/cool.html?"/>
  <action ext="odt" name="edit" urlsrc="http://office:9980/browser/abc/cool.html?"/></app>
  <app name="impress"><action name="view" urlsrc="https://office.example/hosting/view?&lt;ui=UI_LLCC&amp;&gt;a=1&amp;" ext="pptx"/></app>
  <app name="Capabilities"><action ext="" name="getinfo" urlsrc="http://office:9980/hosting/capabilities"/></app>
</net-zone></wopi-discovery>"#;

    #[test]
    fn parses_discovery_and_builds_urls() {
        let a = parse_discovery(DISCOVERY).actions;
        assert_eq!(a.len(), 3);
        assert_eq!(
            a[&("docx".into(), "edit".into())],
            "http://office:9980/browser/abc/cool.html?"
        );
        assert_eq!(
            editor_url(
                &a[&("docx".into(), "edit".into())],
                "http://drivn:8080/wopi/files/7"
            ),
            "http://office:9980/browser/abc/cool.html?WOPISrc=http%3A%2F%2Fdrivn%3A8080%2Fwopi%2Ffiles%2F7"
        );
        assert_eq!(
            editor_url("https://o/view?<ui=UI_LLCC&>a=1&", "x"),
            "https://o/view?a=1&WOPISrc=x"
        );
    }

    #[tokio::test]
    async fn wopi_read_lock_and_save() {
        let app = TestApp::with_office(Some("http://office.invalid".into())).await;
        let discovery = Discovery {
            proof_keys: vec![test_key().to_public_key()],
            ..parse_discovery(DISCOVERY)
        };
        *app.state.office.discovery.write().await = Some((discovery, Instant::now()));
        let admin = app.admin().await;
        let bob = app.user(&admin, "bob").await;
        let f = upload(&app, &admin, None, "letter.docx", b"v1").await["id"]
            .as_i64()
            .unwrap();

        let open = app
            .req(
                "POST",
                &format!("/api/files/{f}/office"),
                Some(&admin),
                None,
            )
            .await
            .json();
        assert_eq!(open["action"], "edit");
        assert!(
            open["url"]
                .as_str()
                .unwrap()
                .contains("WOPISrc=http%3A%2F%2Flocalhost%3A8080%2Fwopi%2Ffiles%2F")
        );
        let token = open["access_token"].as_str().unwrap().to_string();

        let info = app
            .send(signed(
                Request::get(format!("/wopi/files/{f}?access_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            ))
            .await
            .json();
        assert_eq!(info["BaseFileName"], "letter.docx");
        assert_eq!(info["UserCanWrite"], true);
        let body = app
            .send(signed(
                Request::get(format!("/wopi/files/{f}/contents?access_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            ))
            .await
            .body;
        assert_eq!(body, b"v1");

        // Token for another file or a tampered token is rejected.
        let other = upload(&app, &admin, None, "x.docx", b"x").await["id"]
            .as_i64()
            .unwrap();
        assert_eq!(
            app.send(signed(
                Request::get(format!("/wopi/files/{other}?access_token={token}"))
                    .body(Body::empty())
                    .unwrap()
            ))
            .await
            .status,
            StatusCode::UNAUTHORIZED
        );
        let tampered = token.replacen("1.", "2.", 1);
        assert_eq!(
            app.send(signed(
                Request::get(format!("/wopi/files/{f}?access_token={tampered}"))
                    .body(Body::empty())
                    .unwrap()
            ))
            .await
            .status,
            StatusCode::UNAUTHORIZED
        );

        // A valid token without a valid proof (not sent by the office server) is rejected.
        let url = format!("/wopi/files/{f}?access_token={token}");
        assert_eq!(
            app.req("GET", &url, None, None).await.status,
            StatusCode::UNAUTHORIZED
        );
        let mut forged = signed(Request::get(&url).body(Body::empty()).unwrap());
        let ts: i64 = forged.headers()["X-WOPI-TimeStamp"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        forged
            .headers_mut()
            .insert("X-WOPI-TimeStamp", (ts + 1).to_string().parse().unwrap());
        assert_eq!(app.send(forged).await.status, StatusCode::UNAUTHORIZED);

        let op = |o: &str, lock: &str, body: Vec<u8>, path: &str| {
            signed(
                Request::post(format!("{path}?access_token={token}"))
                    .header("X-WOPI-Override", o)
                    .header("X-WOPI-Lock", lock)
                    .body(Body::from(body))
                    .unwrap(),
            )
        };
        let file_path = format!("/wopi/files/{f}");
        let contents_path = format!("/wopi/files/{f}/contents");
        assert_eq!(
            app.send(op("LOCK", "L1", vec![], &file_path)).await.status,
            StatusCode::OK
        );
        // Another lock id conflicts and reports the current lock.
        let res = app.send(op("LOCK", "L2", vec![], &file_path)).await;
        assert_eq!(res.status, StatusCode::CONFLICT);
        assert_eq!(res.headers["X-WOPI-Lock"], "L1");
        // Saving with the wrong lock fails, with the right lock succeeds.
        assert_eq!(
            app.send(op("PUT", "L2", b"bad".to_vec(), &contents_path))
                .await
                .status,
            StatusCode::CONFLICT
        );
        let res = app
            .send(op("PUT", "L1", b"version two".to_vec(), &contents_path))
            .await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(
            app.req(
                "GET",
                &format!("/api/files/{f}/content"),
                Some(&admin),
                None
            )
            .await
            .body,
            b"version two"
        );
        assert_eq!(
            app.send(op("UNLOCK", "L1", vec![], &file_path))
                .await
                .status,
            StatusCode::OK
        );

        // Bob gets a view-only session for a file shared with him, and only after it's shared.
        assert_eq!(
            app.req("POST", &format!("/api/files/{f}/office"), Some(&bob), None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        app.req(
            "POST",
            &format!("/api/files/{f}/shares"),
            Some(&admin),
            Some(serde_json::json!({"username": "bob"})),
        )
        .await;
        // docx has only an "edit" URL in this discovery: Bob gets it with a read-only token.
        let res = app
            .req("POST", &format!("/api/files/{f}/office"), Some(&bob), None)
            .await
            .json();
        assert_eq!(res["action"], "view");
        let pptx = upload(&app, &admin, None, "deck.pptx", b"p").await["id"]
            .as_i64()
            .unwrap();
        app.req(
            "POST",
            &format!("/api/files/{pptx}/shares"),
            Some(&admin),
            Some(serde_json::json!({"username": "bob"})),
        )
        .await;
        let open = app
            .req(
                "POST",
                &format!("/api/files/{pptx}/office"),
                Some(&bob),
                None,
            )
            .await
            .json();
        assert_eq!(open["action"], "view");
        let token = open["access_token"].as_str().unwrap();
        let info = app
            .send(signed(
                Request::get(format!("/wopi/files/{pptx}?access_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            ))
            .await
            .json();
        assert_eq!(info["UserCanWrite"], false);

        // With an editor share, Bob may edit.
        app.req(
            "POST",
            &format!("/api/files/{pptx}/shares"),
            Some(&admin),
            Some(serde_json::json!({"username": "bob", "can_edit": true})),
        )
        .await;
        let open = app
            .req(
                "POST",
                &format!("/api/files/{pptx}/office"),
                Some(&bob),
                None,
            )
            .await
            .json();
        assert_eq!(open["action"], "view"); // this discovery has only "view" for pptx
        let token = open["access_token"].as_str().unwrap();
        let (_, write) = token.rsplit_once('.').unwrap().0.rsplit_once('.').unwrap();
        assert_eq!(write, "0");
    }

    #[tokio::test]
    async fn office_disabled_without_url() {
        let app = TestApp::new().await;
        let admin = app.admin().await;
        let caps = app
            .req("GET", "/api/office", Some(&admin), None)
            .await
            .json();
        assert_eq!(caps["enabled"], false);
    }

    // Test vector signed with `openssl dgst -sha256 -sign` (an independent implementation).
    const PROOF_MODULUS: &str = "rlPL1WjdwvMEFgg3THrgDWtmjVCuIBgAx7h68j/FglPIWTWP6KCVre9p8TXhtuuttMUooB4Z+IIlQFpfHVAEnZRkJtK69b3L8uGbi4b0ulcYXHL13PvMvj54cQYkZ3i4MNRFDsSaRuErhTAHJAT0QjMcwjD8EN+ETg4QLcO3jl+f2tS11q4MsAsMgHx59FIXmwmZHMuHytTF/3VZLO6XecxQzoYpvDYHediw+3wwp3R5VrGk3wg6jQzOM/VmdtRnvVoskiFcxtg3XQ1Rnw+ChdFiI448NzmAo3FqXfSubmMrKDW7GiDRbmomvJLodcYqMgWhQx2DBLGM06eUoS8MbQ==";
    const PROOF_SIG: &str = "E4M80u+m4tLmu6u1mXiEQTK1BUs/YIEzzobzFSi97xeK7e1mrmvq+YDjxsGJ/ut8fItgXsbEW2aVPrD8f6jtTL5kiWA/quqvorHasr32MYiqtyD+UaH7ryvbwgKiZ/JsErjTeW2Ctmmtlyi6H3IAUViFOsxuCiz9J5PE3zRE18QgP2sh1AmbqQUXR8aWj+NVHoLUEDOOdoJsmSgH0ZoYs4RaoW134q+muBoH562tLkvu8p1pbilsDXgtjOqCyl5AK8a/wUCRIXGba9LNA5TebJ87L16uPMjj6aHHNgaK+hUiuKwvIQ2wBg9Ce/Fqga2fAYYT/nfAIRumOcPLtzgkyw==";
    const PROOF_TS: i64 = 639_000_000_000_000_000;
    const PROOF_TOKEN: &str = "1.5.9999999999.1.abcdef";
    const PROOF_URL: &str = "http://drivn:8080/wopi/files/5?access_token=1.5.9999999999.1.abcdef";

    fn proof_headers(proof: &str, old: &str, ts: i64) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("X-WOPI-Proof", proof.parse().unwrap());
        h.insert("X-WOPI-ProofOld", old.parse().unwrap());
        h.insert("X-WOPI-TimeStamp", ts.to_string().parse().unwrap());
        h
    }

    #[test]
    fn verifies_wopi_proofs() {
        let xml = format!(
            r#"<wopi-discovery><proof-key oldvalue="" oldmodulus="{PROOF_MODULUS}" oldexponent="AQAB" value="" modulus="{PROOF_MODULUS}" exponent="AQAB"/></wopi-discovery>"#
        );
        let keys = parse_discovery(&xml).proof_keys;
        assert_eq!(keys.len(), 2);
        let key = &keys[..1];
        let ok = proof_headers(PROOF_SIG, "", PROOF_TS);
        assert!(verify_proof(key, PROOF_TOKEN, PROOF_URL, &ok, PROOF_TS));
        // Case doesn't matter in the URL (it is upper-cased before signing).
        assert!(verify_proof(
            key,
            PROOF_TOKEN,
            &PROOF_URL.to_lowercase(),
            &ok,
            PROOF_TS
        ));
        // Old proof with the current key: the office server is rotating keys.
        let rotated = proof_headers("AAAA", PROOF_SIG, PROOF_TS);
        assert!(verify_proof(
            key,
            PROOF_TOKEN,
            PROOF_URL,
            &rotated,
            PROOF_TS
        ));

        // Another file, another token, a replay or no proof at all are rejected.
        assert!(!verify_proof(
            key,
            PROOF_TOKEN,
            "http://drivn:8080/wopi/files/6?access_token=1.5.9999999999.1.abcdef",
            &ok,
            PROOF_TS
        ));
        assert!(!verify_proof(
            key,
            "1.5.9999999999.1.abcdeg",
            PROOF_URL,
            &ok,
            PROOF_TS
        ));
        assert!(!verify_proof(
            key,
            PROOF_TOKEN,
            PROOF_URL,
            &ok,
            PROOF_TS + 21 * 60 * 10_000_000
        ));
        assert!(!verify_proof(
            key,
            PROOF_TOKEN,
            PROOF_URL,
            &HeaderMap::new(),
            PROOF_TS
        ));
    }

    /// Fixed 1024-bit test key (generated with openssl); stands in for the office server's key.
    fn test_key() -> rsa::PrivateKey {
        let n = |h: &str| BoxedUint::from_be_slice_vartime(&hex::decode(h).unwrap());
        rsa::PrivateKey::from_components(
            n("dec83187abe9b3d5d78fa3a2f40a18774b94bd7c39675ca58684d1c773f3b05388231e5b9d7ea8f6302995a2e33806d25d14baaf987d77f66277161be75c0fa56a4f72adeb52aea5cba4ee81125433764ec87a4b0c9c306b30954454b5809adb39bd58886ff92a6dfa7b26b12d6b0f50eafd152df896ea4b2d7c5b0941250fd7"),
            n("010001"),
            n("b14ba8ff4bf545455db3d68a8ca4ac2be45e8f1e19a104be467bd567620401c3b8881a54d6d642290ad34d5ec06d8a20482b8316d3c8a67bd288eb7371807681b6258cf4b958e9a2979a99706614f474c10e0b102b3cd5a8ca654843ae1b00da8a38261412f8b7d53765880f1829cb66731eb130ab021d8324dfb07c4239fbe1"),
            vec![
                n("f089205ba7e0a8ada5aa092d1811e11cbffa3e2f7febeff1471facfbd90924641c12b6373613fbcf04f023bab83a58570e17007aec22acc62d11d279403eaf3b"),
                n("ed1ade0f8eb63c19df5a5424d711c17c7567e7a749f31965d3a2ee6aa32ecdfbc38430bca7ae6e2f35a6f8e34155878f65ef3071ce4cf88f928399404c571015"),
            ],
        )
        .unwrap()
    }

    /// Adds the proof headers an office server would send for this request.
    fn signed(mut req: Request<Body>) -> Request<Body> {
        use rsa::{
            pkcs1v15::SigningKey,
            signature::{SignatureEncoding, Signer},
        };
        let pq = req.uri().path_and_query().unwrap().as_str().to_string();
        let token = pq
            .split("access_token=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap();
        let url = format!("http://localhost:8080{pq}").to_uppercase();
        let ts = ticks_now();
        let mut msg = Vec::new();
        msg.extend((token.len() as u32).to_be_bytes());
        msg.extend(token.as_bytes());
        msg.extend((url.len() as u32).to_be_bytes());
        msg.extend(url.as_bytes());
        msg.extend(8u32.to_be_bytes());
        msg.extend(ts.to_be_bytes());
        let sig = SigningKey::<Sha256>::new(test_key()).sign(&msg).to_vec();
        let h = req.headers_mut();
        h.insert("X-WOPI-Proof", BASE64.encode(sig).parse().unwrap());
        h.insert("X-WOPI-TimeStamp", ts.to_string().parse().unwrap());
        req
    }
}

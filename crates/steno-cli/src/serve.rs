//! `steno serve` : l'API de l'app (docs/contracts.md §5) en HTTP + SSE, et l'interface web
//! servie depuis le même serveur. Sert aux tests e2e réels (Playwright) et au développement
//! sans Tauri : ouvrir l'adresse affichée au lancement,
//! `http://127.0.0.1:<port>/?backend=http&token=<jeton>`.
//!
//! - `POST /api/invoke/<commande>` : corps = arguments JSON (camelCase) → 200 + JSON, ou
//!   4xx + `{"error": "…"}` (plus `"code"` for the failures the interface tells apart:
//!   `password_required`) ;
//! - `GET /api/events` : flux SSE, `event:` = nom de l'événement, `data:` = charge JSON ;
//! - `GET /api/audio/<id>`: the kept audio of a meeting (D-004), for the interface's player, with
//!   `Range` support.
//!
//! Listens on 127.0.0.1 only. The `/api/*` routes only accept requests from the page served
//! here (see `check_request`): a third-party web page open in the browser can neither call
//! the API nor read the event stream. They also require the server's API token (see
//! `token_ok`): another account or program of the computer, which can reach 127.0.0.1 too,
//! gets 401. The token is printed with the interface's address at start.

use anyhow::Result;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use steno_core::api::ApiError;
use steno_core::core::Core;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_util::sync::CancellationToken;

const LOCAL_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Header carrying the API token. The event stream, which `EventSource` opens without custom
/// headers, takes it as the `token` query parameter instead.
pub(crate) const TOKEN_HEADER: &str = "x-steno-token";

/// Variable that sets the API token (tests and e2e runs); otherwise a random one is drawn.
const TOKEN_ENV: &str = "STENO_SERVE_TOKEN";

/// Shortest token accepted from `STENO_SERVE_TOKEN`.
const MIN_TOKEN_LEN: usize = 32;

/// Largest body of a command call, in bytes: a `.steno` file of 32 MB, the most an import reads,
/// travels in base64 (a third larger) inside its JSON arguments.
const MAX_INVOKE_BODY: usize = 48 * 1024 * 1024;

/// Longest wait, once the server is asked to stop, for the requests still in flight (a
/// command call running an agent); the open event streams end at once.
const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// API token of this server: `STENO_SERVE_TOKEN` when set, otherwise 244 random bits.
pub(crate) fn api_token(from_env: Option<String>) -> Result<String> {
    match from_env.filter(|t| !t.is_empty()) {
        Some(t) if t.len() >= MIN_TOKEN_LEN && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') => Ok(t),
        Some(_) => anyhow::bail!("{TOKEN_ENV} : {MIN_TOKEN_LEN} caractères au moins, lettres, chiffres, - et _ seulement"),
        None => Ok(format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())),
    }
}

/// Comparison whose duration does not depend on where the first difference is.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether a request carries the API token, in the `X-Steno-Token` header or, for the event
/// stream, the `token` query parameter.
pub(crate) fn token_ok(token: &str, headers: &HeaderMap, query: Option<&str>) -> bool {
    let from_header = match headers.get_all(TOKEN_HEADER).iter().collect::<Vec<_>>()[..] {
        [one] => one.to_str().ok(),
        _ => None,
    };
    let from_query = || query?.split('&').find_map(|pair| pair.strip_prefix("token="));
    from_header.or_else(from_query).is_some_and(|given| same_secret(given.as_bytes(), token.as_bytes()))
}

fn single_header<'a>(headers: &'a HeaderMap, name: &header::HeaderName) -> Result<Option<&'a str>, ()> {
    let mut it = headers.get_all(name).iter();
    let Some(first) = it.next() else { return Ok(None) };
    if it.next().is_some() {
        return Err(());
    }
    first.to_str().map(|s| Some(s.trim())).map_err(|_not_text| ())
}

/// Local `Host` header: `127.0.0.1`, `localhost` or `[::1]`, with no port or with the server's
/// port. Any other name (DNS rebinding: `evil.example` resolving to 127.0.0.1) is refused.
fn host_allowed(host: &str, port: u16) -> bool {
    let host = host.to_ascii_lowercase();
    let (name, rest) = match host.find(']') {
        Some(i) if host.starts_with('[') => host.split_at(i + 1),
        _ => match host.find(':') {
            Some(i) => host.split_at(i),
            None => (host.as_str(), ""),
        },
    };
    let port_ok = rest.is_empty() || rest.strip_prefix(':').and_then(|p| p.parse::<u16>().ok()) == Some(port);
    LOCAL_HOSTS.contains(&name) && port_ok
}

/// `Origin` of the served page: the server only listens on IPv4 (no `[::1]`).
fn origin_allowed(origin: &str, port: u16) -> bool {
    let origin = origin.to_ascii_lowercase();
    ["127.0.0.1", "localhost"].iter().any(|h| origin == format!("http://{h}:{port}"))
}

fn json_content_type(ct: &str) -> bool {
    let ct = ct.to_ascii_lowercase();
    match ct.strip_prefix("application/json") {
        Some(rest) => rest.is_empty() || rest.starts_with(';') || rest.starts_with(' '),
        None => false,
    }
}

/// Check of an `/api/*` request: local host, the server's own origin, no cross-site request,
/// and a declared JSON body for command calls (a `text/plain` request sent without a CORS
/// preflight is refused).
pub(crate) fn check_request(port: u16, method: &Method, headers: &HeaderMap) -> Result<(), (StatusCode, &'static str)> {
    let forbidden = |m| Err((StatusCode::FORBIDDEN, m));
    match single_header(headers, &header::HOST) {
        Ok(Some(h)) if host_allowed(h, port) => {}
        _ => return forbidden("hôte non autorisé : l'API n'est servie qu'en local"),
    }
    match single_header(headers, &header::ORIGIN) {
        Ok(None) => {}
        Ok(Some(o)) if origin_allowed(o, port) => {}
        _ => return forbidden("origine non autorisée"),
    }
    match single_header(headers, &header::HeaderName::from_static("sec-fetch-site")) {
        Ok(None) => {}
        Ok(Some(s)) if s.eq_ignore_ascii_case("same-origin") || s.eq_ignore_ascii_case("none") => {}
        _ => return forbidden("requête inter-sites refusée"),
    }
    if method == Method::POST {
        match single_header(headers, &header::CONTENT_TYPE) {
            Ok(Some(ct)) if json_content_type(ct) => {}
            _ => return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, "corps JSON attendu (Content-Type: application/json)")),
        }
    }
    Ok(())
}

/// What the `/api/*` guard checks requests against.
#[derive(Clone)]
struct Access {
    port: u16,
    token: Arc<str>,
}

async fn guard(State(access): State<Access>, req: Request, next: Next) -> Response {
    if let Err((status, msg)) = check_request(access.port, req.method(), req.headers()) {
        return (status, Json(json!({ "error": msg }))).into_response();
    }
    if !token_ok(&access.token, req.headers(), req.uri().query()) {
        let msg = "jeton d'API absent ou invalide : ouvrir l'adresse affichée au lancement de `steno serve`";
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": msg }))).into_response();
    }
    next.run(req).await
}

async fn invoke(State(core): State<Core>, Path(cmd): Path<String>, body: Result<axum::body::Bytes, BytesRejection>) -> Response {
    let body = match body {
        Ok(body) => body,
        // Over `MAX_INVOKE_BODY`: 413, in the API's error format.
        Err(rejection) => {
            let msg = match rejection.status() {
                StatusCode::PAYLOAD_TOO_LARGE => format!("requête trop volumineuse (plus de {} Mo)", MAX_INVOKE_BODY / (1024 * 1024)),
                _ => "requête illisible".to_string(),
            };
            return (rejection.status(), Json(json!({ "error": msg }))).into_response();
        }
    };
    // Corps vide ou absent = aucun argument.
    let args = if body.iter().all(|b| b.is_ascii_whitespace()) {
        Value::Null
    } else {
        match serde_json::from_slice::<Value>(&body) {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": format!("JSON invalide : {e}") }))).into_response(),
        }
    };
    match steno_core::api::dispatch(&core, &cmd, args).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            // Unknown command: 404, whatever the language of the error message.
            let status = match err {
                ApiError::UnknownCommand { .. } => StatusCode::NOT_FOUND,
                ApiError::InvalidArgument(_) | ApiError::Failed(_) => StatusCode::BAD_REQUEST,
                // An agent feature the settings leave unavailable (local model): a state, not a bad request.
                ApiError::Unavailable(_) => StatusCode::CONFLICT,
                // A protected `.steno` file sent without its password: the request is understood,
                // the file cannot be read as is.
                ApiError::PasswordRequired(_) => StatusCode::UNPROCESSABLE_ENTITY,
            };
            // The code, for the failures the interface tells apart (never their text).
            let body = match err.code() {
                Some(code) => json!({ "error": err.to_string(), "code": code }),
                None => json!({ "error": err.to_string() }),
            };
            (status, Json(body)).into_response()
        }
    }
}

/// Kept audio of a meeting (D-004), for the interface's player only: `GET /api/audio/<id>`, with
/// the API token like every `/api/*` route (an `<audio>` element sends no custom header, so it
/// passes the `token` query parameter), answering `Range` requests. 404 when the meeting keeps no
/// audio or is confidential. The file never goes through `invoke`'s data.
async fn audio(State(core): State<Core>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_string);
    let chunk = tokio::task::spawn_blocking(move || core.meeting_audio_chunk(&id, range.as_deref())).await;
    match chunk {
        Ok(Ok(Some(c))) => {
            let status = StatusCode::from_u16(c.status).unwrap_or(StatusCode::OK);
            let (range, mime) = (c.content_range(), c.mime);
            let mut res = (status, c.body).into_response();
            let h = res.headers_mut();
            if let Ok(v) = mime.parse() {
                h.insert(header::CONTENT_TYPE, v);
            }
            h.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
            h.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
            if let Some(v) = range.and_then(|r| r.parse().ok()) {
                h.insert(header::CONTENT_RANGE, v);
            }
            res
        }
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, Json(json!({ "error": "aucun audio conservé pour cette réunion" }))).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("{e:#}") }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

/// Event stream; it ends when `ended` is cancelled (the server stops), since the core it
/// listens to outlives the server.
async fn events(State(core): State<Core>, ended: CancellationToken) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(core.subscribe()).filter_map(|ev| {
        let ev = ev.ok()?;
        let (name, data) = ev.to_wire()?;
        Some(Ok(Event::default().event(name).data(data.to_string())))
    });
    let stream = futures_util::StreamExt::take_until(stream, ended.cancelled_owned());
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// Server routes; `port` is the one it listens on (`Host` and `Origin` checks), `token` the
/// API token every `/api/*` request must carry. Cancelling `streams` ends the event streams.
pub(crate) fn router(core: Core, ui: Option<PathBuf>, port: u16, token: &str, streams: CancellationToken) -> Router {
    let access = Access { port, token: Arc::from(token) };
    let api = Router::new()
        .route("/api/invoke/{cmd}", post(invoke).layer(DefaultBodyLimit::max(MAX_INVOKE_BODY)))
        .route("/api/events", get(move |core| events(core, streams.clone())))
        .route("/api/audio/{id}", get(audio))
        .with_state(core)
        .route_layer(middleware::from_fn_with_state(access, guard));
    match ui {
        Some(dir) => {
            let index = dir.join("index.html");
            api.fallback_service(tower_http::services::ServeDir::new(dir).fallback(tower_http::services::ServeFile::new(index)))
        }
        None => api,
    }
}

/// Serves the API until `stop` resolves (a stop signal, see `shutdown_signal`), then stops the
/// core: the live meeting is ended and the heartbeat released.
pub(crate) async fn run(core: Core, port: u16, ui: Option<PathBuf>, stop: impl Future<Output = ()> + Send + 'static) -> Result<()> {
    let token = api_token(std::env::var(TOKEN_ENV).ok())?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let addr = listener.local_addr()?;
    eprintln!(
        "{}",
        steno_core::i18n::tr(
            core.settings().lang(),
            &format!(
                "Sténo sert l'API sur http://{addr}/api (en-tête X-Steno-Token : {token}) ; \
                 interface : http://{addr}/?backend=http&token={token}"
            ),
            &format!(
                "Sténo serves the API on http://{addr}/api (X-Steno-Token header: {token}); interface: http://{addr}/?backend=http&token={token}"
            )
        )
    );
    let owner = core.clone();
    serve(listener, core, ui, &token, stop, DRAIN_GRACE).await?;
    crate::stop_core(&owner).await;
    Ok(())
}

/// Serves `listener` until `stop` resolves, then signals the core to shut down, ends the open
/// event streams and waits up to `grace` for the requests still in flight.
async fn serve(
    listener: tokio::net::TcpListener,
    core: Core,
    ui: Option<PathBuf>,
    token: &str,
    stop: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> std::io::Result<()> {
    let port = listener.local_addr()?.port();
    let streams = CancellationToken::new();
    let (signal, stopping) = (core.clone(), streams.clone());
    let server = axum::serve(listener, router(core, ui, port, token, streams.clone())).with_graceful_shutdown(async move {
        stop.await;
        signal.shutdown();
        // The graceful shutdown waits for every open response, and an event stream never ends
        // by itself.
        stopping.cancel();
    });
    let deadline = async {
        streams.cancelled().await;
        tokio::time::sleep(grace).await;
    };
    tokio::select! {
        served = server.into_future() => served,
        () = deadline => {
            tracing::warn!("requests still in flight {grace:?} after the stop signal: abandoned");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(header::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    fn status(method: Method, pairs: &[(&str, &str)]) -> Option<StatusCode> {
        check_request(4180, &method, &headers(pairs)).err().map(|(s, _)| s)
    }

    #[test]
    fn local_hosts_only() {
        for h in ["127.0.0.1", "127.0.0.1:4180", "localhost", "LOCALHOST:4180", "[::1]", "[::1]:4180"] {
            assert!(host_allowed(h, 4180), "{h} should be accepted");
        }
        for h in ["evil.example", "evil.example:4180", "127.0.0.1:4181", "localhost:", "localhost.evil.example", "[::1]x", "127.0.0.2", ""]
        {
            assert!(!host_allowed(h, 4180), "{h} should be refused");
        }
        assert_eq!(status(Method::GET, &[]), Some(StatusCode::FORBIDDEN), "Host absent");
        assert_eq!(status(Method::GET, &[("host", "rebind.example:4180")]), Some(StatusCode::FORBIDDEN));
        assert_eq!(status(Method::GET, &[("host", "localhost"), ("host", "evil.example")]), Some(StatusCode::FORBIDDEN));
        assert_eq!(status(Method::GET, &[("host", "127.0.0.1:4180")]), None, "SSE stream of the served page");
    }

    #[test]
    fn command_calls() {
        let ok = [("host", "127.0.0.1:4180"), ("content-type", "application/json")];
        assert_eq!(status(Method::POST, &ok), None);
        assert_eq!(status(Method::POST, &[("host", "localhost"), ("content-type", "application/json; charset=utf-8")]), None);
        assert_eq!(
            status(Method::POST, &[("host", "localhost"), ("content-type", "text/plain")]),
            Some(StatusCode::UNSUPPORTED_MEDIA_TYPE)
        );
        assert_eq!(status(Method::POST, &[("host", "localhost")]), Some(StatusCode::UNSUPPORTED_MEDIA_TYPE));
        assert_eq!(
            status(Method::POST, &[("host", "localhost"), ("content-type", "application/jsonp")]),
            Some(StatusCode::UNSUPPORTED_MEDIA_TYPE)
        );
    }

    #[test]
    fn api_token_is_required() {
        let token = "0123456789abcdef0123456789abcdef";
        assert!(token_ok(token, &headers(&[("x-steno-token", token)]), None));
        assert!(token_ok(token, &HeaderMap::new(), Some(&format!("token={token}"))), "event stream");
        assert!(token_ok(token, &HeaderMap::new(), Some(&format!("a=1&token={token}"))));
        assert!(!token_ok(token, &HeaderMap::new(), None));
        assert!(!token_ok(token, &headers(&[("x-steno-token", "0123456789abcdef0123456789abcdee")]), None));
        assert!(!token_ok(token, &headers(&[("x-steno-token", &token[1..])]), None));
        assert!(!token_ok(token, &headers(&[("x-steno-token", token), ("x-steno-token", token)]), None), "one header");
        assert!(!token_ok(token, &HeaderMap::new(), Some("token=")));
        assert!(!token_ok(token, &HeaderMap::new(), Some(&format!("xtoken={token}"))));
    }

    #[test]
    fn api_token_source() {
        let drawn = api_token(None).unwrap();
        assert_eq!(drawn.len(), 64);
        assert_ne!(drawn, api_token(None).unwrap());
        assert_eq!(api_token(Some(String::new())).unwrap().len(), 64, "empty variable: drawn");
        let set = "e2e-token-0123456789abcdef0123456789";
        assert_eq!(api_token(Some(set.into())).unwrap(), set);
        assert!(api_token(Some("court".into())).is_err());
        assert!(api_token(Some(format!("{set}&x=1"))).is_err(), "would break the query string");
    }

    #[test]
    fn origin_and_cross_site_requests() {
        let base = [("host", "127.0.0.1:4180"), ("content-type", "application/json")];
        let with = |extra: (&'static str, &'static str)| {
            let mut v = base.to_vec();
            v.push(extra);
            status(Method::POST, &v)
        };
        assert_eq!(with(("origin", "http://127.0.0.1:4180")), None);
        assert_eq!(with(("origin", "http://localhost:4180")), None);
        assert_eq!(with(("origin", "https://evil.example")), Some(StatusCode::FORBIDDEN));
        assert_eq!(with(("origin", "http://localhost:3000")), Some(StatusCode::FORBIDDEN));
        assert_eq!(with(("origin", "null")), Some(StatusCode::FORBIDDEN));
        assert_eq!(with(("origin", "http://[::1]:4180")), Some(StatusCode::FORBIDDEN), "IPv4-only server");
        assert_eq!(with(("sec-fetch-site", "same-origin")), None);
        assert_eq!(with(("sec-fetch-site", "none")), None);
        assert_eq!(with(("sec-fetch-site", "cross-site")), Some(StatusCode::FORBIDDEN));
        assert_eq!(with(("sec-fetch-site", "same-site")), Some(StatusCode::FORBIDDEN));
    }

    /// Sends a call of `cmd` with `body` to the server on `port`: its status and body.
    async fn call(port: u16, token: &str, cmd: &str, body: &[u8]) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let head = format!(
            "POST /api/invoke/{cmd} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
             X-Steno-Token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).await.unwrap();
        s.write_all(body).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        let resp = String::from_utf8_lossy(&resp).to_string();
        let status = resp[9..12].parse().unwrap();
        (status, resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
    }

    /// A command call carries up to `MAX_INVOKE_BODY` bytes (a `.steno` file in base64); one byte
    /// more gets 413, in the API's error format.
    #[tokio::test]
    async fn command_bodies_are_bounded() {
        let token = "0123456789abcdef0123456789abcdef";
        let core = Core::new(steno_core::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = router(core, None, port, token, CancellationToken::new());
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        // JSON arguments padded with white space to the limit, then one byte beyond it.
        let mut body = b"{}".to_vec();
        body.resize(MAX_INVOKE_BODY, b' ');
        let (status, answer) = call(port, token, "live_state", &body).await;
        assert_eq!(status, 200, "{answer}");
        assert!(answer.contains("\"call\""), "{answer}");
        body.push(b' ');
        let (status, answer) = call(port, token, "live_state", &body).await;
        assert_eq!(status, 413);
        let error: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(error["error"], "requête trop volumineuse (plus de 48 Mo)");
        server.abort();
    }

    /// A protected `.steno` file sent without its password: 422, with the code the interface
    /// recognises (`password_required`) next to the message; other failures carry no code.
    #[tokio::test]
    async fn a_protected_file_without_its_password_answers_its_code() {
        let token = "0123456789abcdef0123456789abcdef";
        let core = Core::new(steno_core::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut settings = core.settings();
        settings.profile.language = "fr".into();
        core.save_settings(settings).unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, router(core, None, port, token, CancellationToken::new())).await });
        // The password is asked for once the header is checked, before anything is decrypted.
        let file = steno_core::share::protect(b"not even a zip", "synthetic password").unwrap();
        let body = json!({ "data": steno_core::share::encode_base64(&file) }).to_string();
        let (status, answer) = call(port, token, "inspect_meeting_file", body.as_bytes()).await;
        assert_eq!(status, 422, "{answer}");
        let error: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(
            (error["code"].as_str(), error["error"].as_str()),
            (Some("password_required"), Some("ce fichier Sténo est protégé par un mot de passe"))
        );
        let body = json!({ "data": steno_core::share::encode_base64(b"hello") }).to_string();
        let (status, answer) = call(port, token, "inspect_meeting_file", body.as_bytes()).await;
        assert_eq!(status, 400, "{answer}");
        let error: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(error, json!({ "error": "ce fichier n'est pas un fichier Sténo" }));
        server.abort();
    }

    /// The kept audio stream (D-004) needs the API token like every `/api/*` route, and answers 404
    /// for a meeting that keeps no audio.
    #[tokio::test]
    async fn the_audio_stream_needs_the_token() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let token = "0123456789abcdef0123456789abcdef";
        let core = Core::new(steno_core::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, router(core, None, port, token, CancellationToken::new())).await });
        let get = |path: String| async move {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nRange: bytes=0-\r\nConnection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out
        };
        let answer = get("/api/audio/m1".into()).await;
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
        let answer = get(format!("/api/audio/m1?token={token}")).await;
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
        server.abort();
    }

    /// Starts `serve` on a free port with an in-memory core: its port, the sender that plays
    /// Ctrl-C, and the server task.
    async fn serve_until_stopped(
        token: &'static str,
        grace: Duration,
    ) -> (u16, tokio::sync::oneshot::Sender<()>, tokio::task::JoinHandle<std::io::Result<()>>) {
        let core = Core::new(steno_core::db::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let stop_signal = async move {
            let _ = stopped.await;
        };
        let server = tokio::spawn(serve(listener, core, None, token, stop_signal, grace));
        (port, stop, server)
    }

    /// Ctrl-C while a page holds the event stream open: the stream ends and the server returns
    /// at once, without waiting for the page to disconnect (#340).
    #[tokio::test]
    async fn stopping_ends_open_event_streams() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let token = "0123456789abcdef0123456789abcdef";
        // A grace far longer than the bound below: only the end of the stream lets it pass.
        let (port, stop, server) = serve_until_stopped(token, Duration::from_secs(60)).await;
        let mut page = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!("GET /api/events?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        page.write_all(request.as_bytes()).await.unwrap();
        let mut head = vec![0u8; 1024];
        let n = page.read(&mut head).await.unwrap();
        let head = String::from_utf8_lossy(&head[..n]).to_string();
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("text/event-stream"), "{head}");

        stop.send(()).unwrap();
        let returned = tokio::time::timeout(Duration::from_secs(3), server).await;
        assert!(returned.is_ok(), "the server still waits for the open event stream");
        returned.unwrap().unwrap().unwrap();
        // The page sees the end of the stream.
        let mut rest = Vec::new();
        let closed = tokio::time::timeout(Duration::from_secs(3), page.read_to_end(&mut rest)).await;
        assert!(closed.is_ok(), "the event stream is still open");
    }

    /// A request still in flight when the server is asked to stop (here, a body that never
    /// arrives) holds it back for the grace only.
    #[tokio::test]
    async fn stopping_waits_for_requests_in_flight_for_the_grace_only() {
        use tokio::io::AsyncWriteExt;
        let token = "0123456789abcdef0123456789abcdef";
        let (port, stop, server) = serve_until_stopped(token, Duration::from_millis(300)).await;
        let mut caller = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let head = format!(
            "POST /api/invoke/live_state HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
             X-Steno-Token: {token}\r\nContent-Length: 100\r\n\r\n{{"
        );
        caller.write_all(head.as_bytes()).await.unwrap();
        // Lets the server read the request head before it is asked to stop.
        tokio::time::sleep(Duration::from_millis(100)).await;

        stop.send(()).unwrap();
        let returned = tokio::time::timeout(Duration::from_secs(3), server).await;
        assert!(returned.is_ok(), "the server waits for the unfinished request beyond its grace");
        returned.unwrap().unwrap().unwrap();
        drop(caller);
    }
}

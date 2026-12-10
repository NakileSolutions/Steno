//! `stenoaudio:` scheme: the kept audio of a meeting (D-004), for the main window's player only.
//! `stenoaudio://localhost/<meeting id>` answers range requests from the file the core kept; it
//! serves nothing for a confidential meeting, nor to another window. The file never goes through
//! the API's data (`get_meeting_audio` only gives its size, length and cuts).

use crate::AppState;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

/// Scheme the interface builds its player's address with (`convertFileSrc(id, 'stenoaudio')`).
pub(crate) const SCHEME: &str = "stenoaudio";

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).body(Vec::new()).unwrap_or_default()
}

/// Meeting id of a `stenoaudio://localhost/<id>` (or `http://stenoaudio.localhost/<id>`) address.
fn meeting_id(request: &Request<Vec<u8>>) -> Option<String> {
    let id = request.uri().path().trim_start_matches('/');
    let ok = !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then(|| id.to_string())
}

/// Handles a request off the main thread: reading the database and the file may wait.
pub(crate) fn handle<R: Runtime>(ctx: UriSchemeContext<'_, R>, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
    if ctx.webview_label() != "main" {
        responder.respond(empty(StatusCode::FORBIDDEN));
        return;
    }
    let Some(st) = ctx.app_handle().try_state::<AppState>() else {
        responder.respond(empty(StatusCode::SERVICE_UNAVAILABLE));
        return;
    };
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(id) = meeting_id(&request) else {
            responder.respond(empty(StatusCode::NOT_FOUND));
            return;
        };
        let range = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
        let response = match core.meeting_audio_chunk(&id, range) {
            Ok(Some(chunk)) => {
                let mut b = Response::builder()
                    .status(chunk.status)
                    .header(header::CONTENT_TYPE, chunk.mime.as_str())
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CACHE_CONTROL, "no-store");
                if let Some(range) = chunk.content_range() {
                    b = b.header(header::CONTENT_RANGE, range);
                }
                b.body(chunk.body).unwrap_or_default()
            }
            Ok(None) => empty(StatusCode::NOT_FOUND),
            Err(e) => {
                tracing::warn!(meeting = id, "kept audio not served: {e:#}");
                empty(StatusCode::INTERNAL_SERVER_ERROR)
            }
        };
        responder.respond(response);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_meeting_id_is_read_from_the_address() {
        let id = |uri: &str| meeting_id(&Request::builder().uri(uri).body(Vec::new()).unwrap());
        assert_eq!(id("stenoaudio://localhost/2026-03-02-revue-nova"), Some("2026-03-02-revue-nova".into()));
        assert_eq!(id("http://stenoaudio.localhost/m1"), Some("m1".into()));
        assert_eq!(id("stenoaudio://localhost/../steno.db"), None);
        assert_eq!(id("stenoaudio://localhost/"), None);
        assert_eq!(id("stenoaudio://localhost/a/b"), None);
    }
}

//! `steno mcp` : serveur MCP local, stdio, **lecture seule** (PLAN §9).
//! JSON-RPC 2.0, one message per line. Asides (private transcript and requests made in an
//! aside), confidential meetings and confidential projects are never returned.

use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use steno_core::db::{Db, ExtractFilter, has_search_terms};
use steno_core::model::{ActionFilter, Decision, MeetingFilter};

const PROTOCOL: &str = "2025-06-18";
/// The protocol versions the server implements, answered to `initialize` when the client asks for
/// one of them (else [`PROTOCOL`]). Not `2024-11-05` nor `2025-03-26`: the results carry
/// `structuredContent` and the tools a `title`, which those versions do not have.
const SUPPORTED: &[&str] = &[PROTOCOL];

/// Longest message read, in bytes: a request is far shorter. A longer line is answered with an
/// error, and the next one is read.
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Segments of a `get_transcript` page when the call gives no `limit`: about 20 KB of JSON, so
/// that an answer stays well under what MCP clients accept from a tool (Claude Code warns above
/// 10,000 tokens).
const TRANSCRIPT_PAGE: usize = 150;
/// Most segments of a `get_transcript` page, whatever `limit` asks for.
const MAX_TRANSCRIPT_PAGE: usize = 500;
/// Actions or decisions of a `list_actions` / `list_decisions` page when the call gives no
/// `limit`: a long history in one answer would go past what MCP clients accept from a tool.
const LIST_PAGE: usize = 100;
/// Most actions or decisions of a page, whatever `limit` asks for.
const MAX_LIST_PAGE: usize = 500;
/// Longest string argument of a tool call (a search query, an id, a name, a date), in characters.
const MAX_ARG_CHARS: usize = 2_000;

fn tools() -> Value {
    let s = |props: Value, req: &[&str]| json!({"type": "object", "properties": props, "required": req});
    #[expect(non_snake_case, reason = "a shared schema fragment, written like a constant")]
    let PROJECT = json!({"type": ["integer", "string"], "description": "projet : identifiant ou nom (voir list_projects)"});
    #[expect(non_snake_case, reason = "a shared schema fragment, written like a constant")]
    let OFFSET = json!({"type": "integer", "minimum": 0, "description": "premier élément renvoyé (0 par défaut ; next_offset de la page précédente)"});
    #[expect(non_snake_case, reason = "a shared schema fragment, written like a constant")]
    let LIMIT = json!({"type": "integer", "minimum": 1, "maximum": MAX_LIST_PAGE, "description": format!("éléments par page ({LIST_PAGE} par défaut)")});
    const TS: &str = "horodatage RFC 3339 avec décalage, par exemple 2026-11-26T10:40:00+01:00 (le décalage du started_at de la réunion)";
    json!([
        {"name": "search_meetings", "description": "Recherche plein texte dans les transcriptions et comptes rendus des réunions. Renvoie les réunions et des extraits.",
         "inputSchema": s(json!({"query": {"type": "string"}, "from": {"type": "string", "description": "date ISO (incluse)"}, "to": {"type": "string", "description": "date ISO (incluse)"}, "project": PROJECT}), &["query"]),
         "annotations": {"readOnlyHint": true}},
        {"name": "get_meeting", "description": "Détails d'une réunion : titre, dates, intervenants, notes, demandes, décisions, actions.",
         "inputSchema": s(json!({"id": {"type": "string"}}), &["id"]), "annotations": {"readOnlyHint": true}},
        {"name": "get_transcript", "description": "Transcription d'une réunion (sans les apartés), éventuellement entre deux horodatages RFC 3339 (bornes incluses). Par pages : tant que next_offset n'est pas null, rappeler avec offset = next_offset pour la suite.",
         "inputSchema": s(json!({"id": {"type": "string"}, "from_ts": {"type": "string", "description": TS}, "to_ts": {"type": "string", "description": TS},
             "offset": {"type": "integer", "minimum": 0, "description": "premier segment renvoyé (0 par défaut ; next_offset de la page précédente)"},
             "limit": {"type": "integer", "minimum": 1, "maximum": MAX_TRANSCRIPT_PAGE, "description": format!("segments par page ({TRANSCRIPT_PAGE} par défaut)")}}), &["id"]),
         "annotations": {"readOnlyHint": true}},
        {"name": "get_report", "description": "Compte rendu (markdown) d'une réunion.",
         "inputSchema": s(json!({"id": {"type": "string"}}), &["id"]), "annotations": {"readOnlyHint": true}},
        {"name": "list_decisions", "description": "Décisions prises en réunion, les plus récentes d'abord. Par pages : tant que next_offset n'est pas null, rappeler avec offset = next_offset pour la suite.",
         "inputSchema": s(json!({"since": {"type": "string", "description": "date ISO"}, "project": PROJECT, "offset": OFFSET, "limit": LIMIT}), &[]), "annotations": {"readOnlyHint": true}},
        {"name": "list_actions", "description": "Actions décidées en réunion (qui / quoi / échéance) : en cours d'abord, puis réunion la plus récente d'abord. Par pages : tant que next_offset n'est pas null, rappeler avec offset = next_offset pour la suite.",
         "inputSchema": s(json!({"status": {"type": "string", "enum": ["open", "done"]}, "owner": {"type": "string"}, "project": PROJECT,
             "from": {"type": "string", "description": "date ISO de la réunion (incluse)"}, "to": {"type": "string", "description": "date ISO de la réunion (incluse)"},
             "offset": OFFSET, "limit": LIMIT}), &[]),
         "annotations": {"readOnlyHint": true}},
        {"name": "list_report_templates", "description": "Formats de compte rendu de l'utilisateur (prédéfinis puis perso) : nom, description et consignes de rédaction, pour réécrire un compte rendu dans le format voulu.",
         "inputSchema": s(json!({}), &[]), "annotations": {"readOnlyHint": true}},
        {"name": "list_projects", "description": "Projets de l'utilisateur (réunions regroupées à la main) : nom, contexte de base, nombre de réunions et d'actions en attente, dernière et prochaine réunion.",
         "inputSchema": s(json!({"include_archived": {"type": "boolean"}}), &[]), "annotations": {"readOnlyHint": true}},
        {"name": "get_project", "description": "Un projet : contexte de base, état rédigé par l'agent, actions en attente (avec leur vérification par l'agent et sa preuve) et décisions encore valables.",
         "inputSchema": s(json!({"project": PROJECT}), &["project"]), "annotations": {"readOnlyHint": true}},
        {"name": "list_extracts", "description": "Extraits enregistrés par l'utilisateur : passages de transcription (sans les apartés) avec leur réunion, leurs heures et leur titre ou commentaire. Réunion la plus récente d'abord. Par pages : tant que next_offset n'est pas null, rappeler avec offset = next_offset pour la suite.",
         "inputSchema": s(json!({"meeting_id": {"type": "string", "description": "seulement les extraits de cette réunion"}, "project": PROJECT, "offset": OFFSET, "limit": LIMIT}), &[]),
         "annotations": {"readOnlyHint": true}}
    ])
}

fn arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
}

/// Non-negative integer argument `k`, if given (absent or `null`: none): a JSON integer, or a
/// string of digits.
///
/// # Errors
///
/// Any other value.
fn count_arg(a: &Value, k: &str) -> Result<Option<usize>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("{k} : entier positif ou nul attendu (reçu : {v})")),
    }
}

/// The page of `list` that `offset` and `limit` ask for ([`LIST_PAGE`] items by default, at most
/// [`MAX_LIST_PAGE`]), under `key`, with `next_offset`: where the next page starts, `null` on the
/// last one.
fn list_page<T: serde::Serialize>(list: Vec<T>, a: &Value, key: &str) -> Result<Value> {
    let offset = count_arg(a, "offset")?.unwrap_or(0);
    let limit = match count_arg(a, "limit")? {
        Some(0) => anyhow::bail!("limit : au moins 1"),
        Some(n) => n.min(MAX_LIST_PAGE),
        None => LIST_PAGE,
    };
    let total = list.len();
    let page: Vec<T> = list.into_iter().skip(offset).take(limit).collect();
    let end = offset.saturating_add(page.len());
    Ok(json!({key: page, "next_offset": (end < total).then_some(end)}))
}

/// Meeting that can be looked up: existing and not confidential. Same answer for both refusal
/// cases, so the existence of a confidential meeting is never revealed.
fn public_meeting(db: &Db, a: &Value) -> Result<String> {
    let id = arg(a, "id").ok_or_else(|| anyhow::anyhow!("id manquant"))?;
    match db.get_meeting(id)? {
        Some(m) if !m.confidential => Ok(id.to_string()),
        _ => anyhow::bail!("réunion introuvable"),
    }
}

/// Project named by `project` (id or name, case-insensitive), if given. A confidential or
/// unknown project gives the same error, so a confidential project's existence is never revealed.
fn project_arg(db: &Db, a: &Value) -> Result<Option<i64>> {
    let Some(v) = a.get("project").filter(|v| !v.is_null()) else { return Ok(None) };
    let found = match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => match s.trim().parse::<i64>() {
            Ok(id) => Some(id),
            Err(_) => {
                let want = s.trim().to_lowercase();
                db.list_public_projects(true)?.into_iter().map(|p| p.project).find(|p| p.name.to_lowercase() == want).map(|p| p.id)
            }
        },
        _ => None,
    };
    match found {
        Some(id) if db.is_public_project(id)? => Ok(Some(id)),
        _ => anyhow::bail!("projet introuvable"),
    }
}

/// Decisions as if the `hidden` meetings did not exist: none of theirs, and one that a hidden
/// meeting replaced still stands.
fn public_decisions(mut list: Vec<Decision>, hidden: &HashSet<String>) -> Vec<Decision> {
    list.retain(|d| !hidden.contains(&d.meeting_id));
    for d in &mut list {
        if d.replaced_in.as_ref().is_some_and(|m| hidden.contains(m)) {
            d.replaced_in = None;
            d.replaced_by = None;
        }
    }
    list
}

/// The result of tool `name`: always a JSON object, as MCP requires of `structuredContent` (a
/// list comes under a key named after it: `{"actions": [...]}`).
pub(crate) fn call_tool(db: &Db, name: &str, a: &Value) -> Result<Value> {
    let project = project_arg(db, a)?;
    Ok(match name {
        "list_projects" => {
            let all = a.get("include_archived").and_then(|v| v.as_bool()).unwrap_or(false);
            let projects: Vec<Value> = db
                .list_public_projects(all)?
                .into_iter()
                .map(|p| {
                    json!({
                        "id": p.project.id, "name": p.project.name, "context": p.project.context, "archived": p.project.archived,
                        "meeting_count": p.meeting_count, "open_actions": p.open_actions,
                        "last_meeting_at": p.last_meeting_at, "next_meeting_at": p.next_meeting_at
                    })
                })
                .collect();
            json!({"projects": projects})
        }
        "get_project" => {
            let id = project.ok_or_else(|| anyhow::anyhow!("projet manquant"))?;
            let p = db.get_project(id)?.ok_or_else(|| anyhow::anyhow!("projet introuvable"))?;
            let hidden = db.confidential_meeting_ids()?;
            let mut actions = db.list_actions(&ActionFilter { status: Some("open".into()), project_id: Some(id), ..Default::default() })?;
            actions.retain(|x| !hidden.contains(&x.meeting_id));
            let mut decisions = public_decisions(db.list_decisions(None, Some(id))?, &hidden);
            decisions.retain(|d| d.replaced_in.is_none());
            json!({
                "id": p.id, "name": p.name, "context": p.context, "archived": p.archived,
                "status": db.project_status(id)?.map(|s| json!({"markdown": s.markdown, "updated_at": s.updated_at})),
                "open_actions": actions, "decisions": decisions
            })
        }
        "search_meetings" => {
            let q = arg(a, "query").unwrap_or("");
            // Without a word to look for, the text filter would be dropped and the latest meetings
            // would read as matches: refuse, unless a date or project filter asks for a listing.
            if !has_search_terms(q) && arg(a, "from").is_none() && arg(a, "to").is_none() && project.is_none() {
                anyhow::bail!("query has no word to search for: give a word, or a date (from, to) or project filter");
            }
            // Confidential meetings are removed before the 20-result limit: they never hide
            // older public meetings.
            let meetings = db.list_meetings(&MeetingFilter {
                query: Some(q.to_string()),
                from: arg(a, "from").map(String::from),
                to: arg(a, "to").map(String::from),
                limit: Some(500),
                project_id: project,
                ..Default::default()
            })?;
            let hits = db.search_public_in(q, 30, project)?;
            json!({
                "meetings": meetings.iter().filter(|m| !m.meeting.confidential).take(20).map(|m| json!({
                    "id": m.meeting.id, "title": m.meeting.title, "started_at": m.meeting.started_at, "snippet": m.snippet
                })).collect::<Vec<_>>(),
                "hits": hits
            })
        }
        "list_extracts" => {
            // The same refusal for an unknown and a confidential meeting (which has no extract).
            let meeting = match arg(a, "meeting_id") {
                Some(id) => match db.get_meeting(id)? {
                    Some(m) if !m.confidential => Some(id),
                    _ => anyhow::bail!("réunion introuvable"),
                },
                None => None,
            };
            let extracts: Vec<Value> = db
                .extracts(&ExtractFilter { meeting_id: meeting, project_id: project, public_only: true, limit: None })?
                .into_iter()
                .map(|e| {
                    let sentences: Vec<Value> = e
                        .sentences
                        .iter()
                        .map(|s| json!({"ts": s.ts, "speaker": s.display_name.clone().unwrap_or_else(|| s.speaker.clone()), "text": s.text}))
                        .collect();
                    json!({
                        "id": e.id, "meeting_id": e.meeting_id, "meeting_title": e.meeting_title, "meeting_started_at": e.meeting_started_at,
                        "project_id": e.project_id, "t0": e.t0, "t1": e.t1, "title": e.title, "created_at": e.created_at, "sentences": sentences
                    })
                })
                .collect();
            list_page(extracts, a, "extracts")?
        }
        "get_meeting" => {
            let id = public_meeting(db, a)?;
            let mut detail = db.meeting_detail(&id)?.ok_or_else(|| anyhow::anyhow!("réunion introuvable"))?;
            // Without the answers that may quote a meeting made confidential since.
            detail.requests = db.replayable_requests(&id)?;
            detail.requests.retain(|r| r.origin != "hotkey");
            detail.decisions = public_decisions(detail.decisions, &db.confidential_meeting_ids()?);
            // Notes typed during an aside stay the user's own.
            detail.notes = db.public_notes(&id)?;
            let mut d = serde_json::to_value(detail)?;
            if let Some(m) = d.get_mut("meeting").and_then(|m| m.as_object_mut()) {
                m.remove("agent_session_id");
            }
            if let Some(o) = d.as_object_mut() {
                o.remove("report");
            }
            d
        }
        "get_transcript" => {
            let id = public_meeting(db, a)?;
            // A bound that is given (not absent, null or empty) but is not an RFC 3339 timestamp
            // with an offset is refused rather than ignored, which would return the whole
            // transcript as if it were the window asked for.
            let bound = |k: &str| match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(v)) if v.is_empty() => Ok(None),
                Some(v) => v.as_str().and_then(steno_protocol::parse_rfc3339).map(Some).ok_or_else(|| {
                    anyhow::anyhow!("{k} : horodatage RFC 3339 avec décalage attendu, par exemple 2026-11-26T10:40:00+01:00 (reçu : {v})")
                }),
            };
            let (from, to) = (bound("from_ts")?, bound("to_ts")?);
            let segs: Vec<Value> = db
                .segments(&id, false, false)?
                .into_iter()
                .filter(|s| {
                    let t = steno_protocol::parse_rfc3339(&s.ts);
                    match t {
                        Some(t) => from.as_ref().map(|f| t >= *f).unwrap_or(true) && to.as_ref().map(|x| t <= *x).unwrap_or(true),
                        None => true,
                    }
                })
                .map(|s| json!({"ts": s.ts, "speaker": s.speaker, "text": s.text}))
                .collect();
            let offset = count_arg(a, "offset")?.unwrap_or(0);
            let limit = match count_arg(a, "limit")? {
                Some(0) => anyhow::bail!("limit : au moins 1"),
                Some(n) => n.min(MAX_TRANSCRIPT_PAGE),
                None => TRANSCRIPT_PAGE,
            };
            let total = segs.len();
            let page: Vec<Value> = segs.into_iter().skip(offset).take(limit).collect();
            let end = offset.saturating_add(page.len());
            let next_offset = (end < total).then_some(end);
            json!({"id": id, "segments": page, "total": total, "next_offset": next_offset})
        }
        "get_report" => {
            let id = public_meeting(db, a)?;
            match db.get_report(&id)? {
                Some(r) => json!({"id": id, "version": r.version, "correlated": r.correlated, "markdown": r.markdown}),
                None => json!({"id": id, "markdown": null, "message": "pas encore de compte rendu"}),
            }
        }
        "list_decisions" => {
            let hidden = db.confidential_meeting_ids()?;
            // Confidential meetings are left out before the page is cut: they never take a place in it.
            list_page(public_decisions(db.list_decisions(arg(a, "since"), project)?, &hidden), a, "decisions")?
        }
        "list_actions" => {
            let hidden = db.confidential_meeting_ids()?;
            let mut v = db.list_actions(&ActionFilter {
                status: arg(a, "status").map(String::from),
                owner: arg(a, "owner").map(String::from),
                from: arg(a, "from").map(String::from),
                to: arg(a, "to").map(String::from),
                project_id: project,
            })?;
            v.retain(|x| !hidden.contains(&x.meeting_id));
            list_page(v, a, "actions")?
        }
        "list_report_templates" => {
            let s = steno_core::settings::Settings::load(db)?;
            json!({"default": s.report.default_template, "templates": steno_core::report::templates(&s)})
        }
        other => anyhow::bail!("outil inconnu : {other}"),
    })
}

/// Traite un message JSON-RPC ; renvoie la réponse (ou rien pour une notification).
///
/// A response from the client (`result` or `error`, no `method`) is never answered either:
/// JSON-RPC forbids it, and the client would get an error under the id of one of its own requests.
pub(crate) fn handle(db: &Db, msg: &Value) -> Option<Value> {
    if msg.get("method").is_none() && (msg.get("result").is_some() || msg.get("error").is_some()) {
        return None;
    }
    let id = msg.get("id").cloned()?; // notification : pas de réponse
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        let message = "requête invalide : method manquant ou pas une chaîne";
        return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": message}}));
    };
    let result: Result<Value, (i64, String)> = match method {
        "initialize" => {
            // A version the server does not implement gets its own: the client decides whether to go on.
            let asked = msg.pointer("/params/protocolVersion").and_then(Value::as_str);
            let pv = asked.filter(|v| SUPPORTED.contains(v)).unwrap_or(PROTOCOL);
            Ok(json!({
                "protocolVersion": pv,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "steno", "title": "Sténo — réunions", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Accès en lecture seule aux réunions transcrites par Sténo (comptes rendus, décisions, actions, transcriptions sans apartés)."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => match tool_call(msg) {
            Err(invalid) => Err((-32602, invalid)),
            Ok((name, args)) => match checked_args(args).and_then(|args| call_tool(db, name, &args)) {
                // Compact: the value is also in `structuredContent`, and a client caps a tool's answer.
                Ok(v) => Ok(json!({"content": [{"type": "text", "text": serde_json::to_string(&v).unwrap_or_default()}],
                                   "structuredContent": v, "isError": false})),
                Err(e) => Ok(json!({"content": [{"type": "text", "text": format!("Erreur : {e}")}], "isError": true})),
            },
        },
        "resources/list" => Ok(json!({"resources": []})),
        "prompts/list" => Ok(json!({"prompts": []})),
        _ => Err((-32601, format!("méthode inconnue : {method}"))),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
    })
}

/// The tool name and arguments of a `tools/call` request: `params` an object, `name` one of
/// [`tools`], `arguments` an object when present (absent or `null`: no arguments).
///
/// # Errors
///
/// A malformed call, answered as a protocol error (invalid params), not as a tool result.
fn tool_call(msg: &Value) -> Result<(&str, Value), String> {
    let params = msg.get("params").and_then(Value::as_object).ok_or("params manquant ou pas un objet")?;
    let name = params.get("name").and_then(Value::as_str).ok_or("nom d'outil manquant ou pas une chaîne")?;
    if !tools().as_array().is_some_and(|all| all.iter().any(|t| t["name"] == name)) {
        return Err(format!("outil inconnu : {name}"));
    }
    match params.get("arguments") {
        None | Some(Value::Null) => Ok((name, json!({}))),
        Some(args @ Value::Object(_)) => Ok((name, args.clone())),
        Some(_) => Err("arguments pas un objet".into()),
    }
}

/// The arguments of a tool call with each string on one line, as `steno_core::checked_line` cleans
/// it.
///
/// # Errors
///
/// Refuses a string of more than [`MAX_ARG_CHARS`] characters.
fn checked_args(mut args: Value) -> Result<Value> {
    if let Value::Object(fields) = &mut args {
        for value in fields.values_mut() {
            if let Value::String(s) = value {
                *s = steno_core::checked_line("argument", s, MAX_ARG_CHARS)?;
            }
        }
    }
    Ok(args)
}

/// Error answer to a message whose id is unknown.
fn unidentified_error(code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": null, "error": {"code": code, "message": message}})
}

/// The answer to a line of `len` bytes, `line` holding at most [`MAX_LINE_BYTES`] of them (none
/// for a notification or a blank line).
fn answer(db: &Db, line: &[u8], len: usize) -> Option<Value> {
    if len > MAX_LINE_BYTES {
        return Some(unidentified_error(-32600, &format!("message trop long (plus de {} Mo)", MAX_LINE_BYTES / (1024 * 1024))));
    }
    if line.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    match serde_json::from_slice::<Value>(line) {
        // MCP 2025-06-18 removed JSON-RPC batches.
        Ok(Value::Array(_)) => Some(unidentified_error(-32600, "lots de messages non pris en charge")),
        Ok(msg) => handle(db, &msg),
        Err(_) => Some(unidentified_error(-32700, "JSON invalide")),
    }
}

/// Answers the messages of `input`, one per line, on `output`, until `input` ends.
fn serve_lines(db: &Db, input: &mut impl BufRead, output: &mut impl Write) -> Result<()> {
    let mut line = Vec::new();
    while let Some(len) = steno_core::read_bounded_line(input, &mut line, MAX_LINE_BYTES)? {
        if let Some(r) = answer(db, &line, len) {
            writeln!(output, "{}", serde_json::to_string(&r)?)?;
            output.flush()?;
        }
    }
    Ok(())
}

pub(crate) fn serve(db: Db) -> Result<()> {
    serve_lines(&db, &mut std::io::stdin().lock(), &mut std::io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;
    use steno_core::model::{NewAction, ReplacedDecision};

    #[test]
    fn protocole_mcp() {
        let db = Db::open_in_memory().unwrap();
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert!(handle(&db, &json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 10);
        let r =
            handle(&db, &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"list_report_templates","arguments":{}}}))
                .unwrap();
        assert_eq!(r["result"]["isError"], false);
        let tpl = &r["result"]["structuredContent"];
        assert_eq!(tpl["default"], "standard");
        assert!(tpl["templates"].as_array().unwrap().iter().any(|t| t["id"] == "mail" && t["instructions"].as_str().unwrap().len() > 20));
        let r =
            handle(&db, &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_actions","arguments":{}}})).unwrap();
        assert_eq!(r["result"]["isError"], false);
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_report","arguments":{"id":"x"}}}))
            .unwrap();
        assert_eq!(r["result"]["isError"], true, "unknown meeting");
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("réunion introuvable"));
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":5,"method":"nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }

    /// MCP 2025-06-18: a tool result's `structuredContent` is an object, never an array, whatever
    /// the tool and even when it found nothing.
    #[test]
    fn structured_content_is_always_an_object() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
        let args = json!({"id": "pub", "query": "Brindille", "project": null});
        for tool in tools().as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            if name == "get_project" {
                continue; // needs a project, checked below
            }
            let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name": name, "arguments": args}});
            let r = &handle(&db, &msg).unwrap()["result"];
            assert_eq!(r["isError"], false, "{name}: {r}");
            assert!(r["structuredContent"].is_object(), "{name}: {r}");
        }
        let core = steno_core::core::Core::new(db.clone(), Default::default()).unwrap();
        let p = core.create_project("Orion").unwrap().project.id;
        let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name": "get_project", "arguments": {"project": p}}});
        assert!(handle(&db, &msg).unwrap()["result"]["structuredContent"].is_object());
        for (tool, key) in [("list_actions", "actions"), ("list_decisions", "decisions"), ("list_projects", "projects")] {
            assert!(call_tool(&db, tool, &json!({})).unwrap()[key].is_array(), "{tool}");
        }
    }

    /// The kept audio of a meeting (D-004) never reaches the MCP server: no tool names it, and no
    /// tool's answer about a meeting that keeps its audio says anything of it.
    #[test]
    fn kept_audio_is_absent_from_every_tool() {
        let db = Db::open_in_memory().unwrap();
        let mut m = meeting("aud", "Revue Nova");
        m.status = "planned".into();
        db.insert_meeting(&m).unwrap();
        let core = steno_core::core::Core::new(db.clone(), Default::default()).unwrap();
        assert_eq!(core.set_keep_audio("aud", true).unwrap().state, "on");
        let names = tools().to_string();
        assert!(!names.contains("audio"), "{names}");
        let args = json!({"id": "aud", "query": "Nova", "project": null});
        for tool in tools().as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            if name == "get_project" {
                continue;
            }
            let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name": name, "arguments": args}});
            let answer = handle(&db, &msg).unwrap().to_string();
            for word in ["meeting_audio", "keep_audio", "duration_s", "audio/"] {
                assert!(!answer.contains(word), "{name}: {answer}");
            }
        }
    }

    #[test]
    fn malformed_tool_calls_are_invalid_params() {
        let db = Db::open_in_memory().unwrap();
        let call = |params: Option<Value>| {
            let mut msg = json!({"jsonrpc":"2.0","id":7,"method":"tools/call"});
            if let Some(p) = params {
                msg["params"] = p;
            }
            handle(&db, &msg).unwrap()
        };
        for (params, case) in [
            (None, "no params"),
            (Some(json!(["list_actions"])), "params not an object"),
            (Some(json!({})), "no name"),
            (Some(json!({"name": 42})), "name not a string"),
            (Some(json!({"name": "nope"})), "unknown tool"),
            (Some(json!({"name": ""})), "empty name"),
            (Some(json!({"name": "get_report", "arguments": 42})), "arguments not an object"),
            (Some(json!({"name": "get_report", "arguments": ["x"]})), "arguments an array"),
        ] {
            let r = call(params);
            assert_eq!(r["error"]["code"], -32602, "{case}: {r}");
            assert_eq!(r["id"], 7, "{case}");
            assert!(r.get("result").is_none(), "{case}");
        }
        let r = call(Some(json!({"name": "nope"})));
        assert_eq!(r["error"]["message"], "outil inconnu : nope");
        // Without arguments, or with null ones, a known tool runs with none.
        assert_eq!(call(Some(json!({"name": "list_actions"})))["result"]["isError"], false);
        assert_eq!(call(Some(json!({"name": "list_actions", "arguments": null})))["result"]["isError"], false);
        // A failure inside a known tool is still a tool result.
        let r = call(Some(json!({"name": "get_report", "arguments": {}})));
        assert_eq!(r["result"]["isError"], true, "missing id: {r}");
        let r = call(Some(json!({"name": "get_report", "arguments": {"id": "x"}})));
        assert_eq!(r["result"]["isError"], true, "unknown meeting: {r}");
    }

    fn meeting(id: &str, title: &str) -> steno_core::model::Meeting {
        steno_core::model::Meeting {
            id: id.into(),
            title: Some(title.into()),
            title_source: None,
            started_at: "2026-11-26T10:30:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        }
    }

    /// A window bound that is given is applied, or refused when it cannot be read: never dropped,
    /// which would return the whole transcript as if it were the window asked for.
    #[test]
    fn transcript_window_bounds_are_applied_or_refused() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
        for (i, ts) in ["2026-11-26T10:30:00+01:00", "2026-11-26T10:41:00+01:00", "2026-11-26T10:50:00+01:00"].iter().enumerate() {
            db.insert_segment(&steno_core::db::NewSegment {
                meeting_id: "pub".into(),
                ts: (*ts).into(),
                t0: Some(i as f64),
                t1: Some(i as f64 + 0.5),
                channel: "them".into(),
                speaker: "Eux".into(),
                text: format!("phrase {i}"),
                private: false,
                is_echo: false,
            })
            .unwrap();
        }
        let texts = |args: Value| -> Vec<String> {
            let r = call_tool(&db, "get_transcript", &args).unwrap();
            r["segments"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(texts(json!({"id": "pub"})).len(), 3);
        assert_eq!(texts(json!({"id": "pub", "from_ts": "2026-11-26T10:40:00+01:00", "to_ts": "2026-11-26T10:45:00+01:00"})), ["phrase 1"]);
        assert_eq!(texts(json!({"id": "pub", "from_ts": "2026-11-26T09:40:00Z", "to_ts": ""})), ["phrase 1", "phrase 2"]);
        for (key, bad) in [
            ("from_ts", json!("hier")),
            ("from_ts", json!("2026-11-26T10:40:00")),
            ("to_ts", json!("2026-11-26")),
            ("to_ts", json!("10:45")),
            ("from_ts", json!(1_700_000_000)),
        ] {
            let err = call_tool(&db, "get_transcript", &json!({"id": "pub", key: bad})).unwrap_err().to_string();
            assert!(err.starts_with(&format!("{key} : ")) && err.contains("2026-11-26T10:40:00+01:00"), "{key} {bad}: {err}");
        }
    }

    /// A long transcript comes in pages: walking them returns every segment once, in order, and
    /// each answer stays far below what MCP clients accept from a tool.
    #[test]
    fn transcript_comes_in_pages() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&meeting("long", "Revue ORION")).unwrap();
        for i in 0..1000 {
            db.insert_segment(&steno_core::db::NewSegment {
                meeting_id: "long".into(),
                ts: format!("2026-11-26T{:02}:{:02}:{:02}+01:00", 10 + i / 3600, i / 60 % 60, i % 60),
                t0: Some(f64::from(i)),
                t1: Some(f64::from(i) + 0.5),
                channel: "them".into(),
                speaker: "Marie".into(),
                text: format!("phrase {i} : on garde le verrou de créneau et on relance la recette de l'export vendredi"),
                private: false,
                is_echo: false,
            })
            .unwrap();
        }
        let page = |args: Value| {
            let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_transcript","arguments":args}});
            let line = serde_json::to_string(&handle(&db, &msg).unwrap()).unwrap();
            let r: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(r["result"]["isError"], false, "{line}");
            (r["result"]["structuredContent"].clone(), line.len())
        };
        let (mut seen, mut offset, mut pages) = (Vec::new(), json!(null), 0);
        loop {
            let (p, bytes) = page(json!({"id": "long", "offset": offset}));
            assert!(bytes < 60_000, "page {pages}: {bytes} bytes");
            assert_eq!(p["total"], 1000);
            seen.extend(p["segments"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap().to_string()));
            pages += 1;
            offset = p["next_offset"].clone();
            if offset.is_null() {
                break;
            }
            assert_eq!(offset, seen.len(), "the next page starts after this one");
        }
        assert!(pages > 1);
        assert_eq!(seen.len(), 1000);
        assert!(seen.iter().enumerate().all(|(i, t)| t.starts_with(&format!("phrase {i} :"))), "every segment once, in order");

        let (p, _) = page(json!({"id": "long", "offset": 990, "limit": 5}));
        assert_eq!((p["segments"].as_array().unwrap().len(), &p["next_offset"]), (5, &json!(995)));
        let (p, _) = page(json!({"id": "long", "offset": 998, "limit": 5}));
        assert_eq!((p["segments"].as_array().unwrap().len(), &p["next_offset"]), (2, &Value::Null));
        let (p, _) = page(json!({"id": "long", "offset": "5000"}));
        assert_eq!((p["segments"].as_array().unwrap().len(), &p["next_offset"]), (0, &Value::Null));
        let (p, _) = page(json!({"id": "long", "limit": 100_000}));
        assert_eq!(p["segments"].as_array().unwrap().len(), MAX_TRANSCRIPT_PAGE, "limit capped");
        for bad in [json!({"limit": 0}), json!({"limit": -3}), json!({"offset": "dix"}), json!({"offset": 1.5})] {
            let mut args = bad.clone();
            args["id"] = json!("long");
            assert!(call_tool(&db, "get_transcript", &args).is_err(), "{bad}");
        }
    }

    /// Actions and decisions come in pages, most recent meeting first; a confidential meeting's
    /// never takes a place in a page.
    #[test]
    fn actions_and_decisions_come_in_pages() {
        let db = Db::open_in_memory().unwrap();
        for (day, id) in [(10, "a"), (11, "b"), (12, "c"), (13, "conf")] {
            let mut m = meeting(id, &format!("Daily {id}"));
            m.started_at = format!("2026-11-{day}T10:30:00+01:00");
            db.insert_meeting(&m).unwrap();
            let decisions: Vec<String> = (0..50).map(|i| format!("décision {id}-{i}")).collect();
            let actions: Vec<NewAction> = (0..50).map(|i| NewAction { text: format!("action {id}-{i}"), ..Default::default() }).collect();
            db.replace_decisions_actions(id, &decisions, &actions).unwrap();
        }
        db.set_confidential("conf", true).unwrap();
        let call = |name: &str, args: Value| call_tool(&db, name, &args).unwrap();
        let texts = |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(|x| x["text"].as_str().unwrap().to_string()).collect() };
        for (tool, key) in [("list_actions", "actions"), ("list_decisions", "decisions")] {
            let first = call(tool, json!({}));
            let page = texts(&first[key]);
            assert_eq!((page.len(), &first["next_offset"]), (100, &json!(100)), "{tool}");
            assert!(page[0].ends_with("c-0") && page[50].ends_with("b-0"), "{tool}: most recent first: {page:?}");
            let second = call(tool, json!({"offset": first["next_offset"]}));
            let rest = texts(&second[key]);
            assert_eq!((rest.len(), &second["next_offset"]), (50, &Value::Null), "{tool}");
            assert!(rest.iter().all(|t| t.contains(" a-")), "{tool}: {rest:?}");
            let small = call(tool, json!({"limit": 30, "offset": 140}));
            assert_eq!((texts(&small[key]).len(), &small["next_offset"]), (10, &Value::Null), "{tool}");
            assert_eq!(texts(&call(tool, json!({"limit": 10_000}))[key]).len(), 150, "{tool}");
            assert!(call_tool(&db, tool, &json!({"limit": 0})).is_err(), "{tool}");
            assert!(call_tool(&db, tool, &json!({"offset": "dix"})).is_err(), "{tool}");
        }
        let window = call("list_actions", json!({"from": "2026-11-11", "to": "2026-11-11"}));
        let page = texts(&window["actions"]);
        assert_eq!(page.len(), 50);
        assert!(page.iter().all(|t| t.contains(" b-")), "{page:?}");
    }

    #[test]
    fn search_not_hidden_by_confidential_meetings() {
        let db = Db::open_in_memory().unwrap();
        let mut old = meeting("ancienne", "Revue Brindille");
        old.started_at = "2026-01-05T10:00:00+01:00".into();
        db.insert_meeting(&old).unwrap();
        for i in 0..25 {
            let mut m = meeting(&format!("conf-{i}"), &format!("Brindille confidentielle {i}"));
            m.started_at = format!("2026-11-{:02}T10:00:00+01:00", i + 1);
            db.insert_meeting(&m).unwrap();
            db.set_confidential(&m.id, true).unwrap();
        }
        let found = call_tool(&db, "search_meetings", &json!({"query": "Brindille"})).unwrap();
        let ids: Vec<&str> = found["meetings"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["ancienne"], "25 recent confidential meetings do not hide the public meeting");
    }

    #[test]
    fn confidential_meetings_and_asides_left_out() {
        let db = Db::open_in_memory().unwrap();
        for (id, title) in [("pub", "Daily ORION"), ("conf", "Point RH")] {
            db.insert_meeting(&meeting(id, title)).unwrap();
            db.insert_segment(&steno_core::db::NewSegment {
                meeting_id: id.into(),
                ts: steno_core::now_iso(),
                t0: Some(1.0),
                t1: Some(2.0),
                channel: "them".into(),
                speaker: "Eux".into(),
                text: format!("Brindille dans {title}"),
                private: false,
                is_echo: false,
            })
            .unwrap();
            db.save_report(id, &format!("# {title}\n\nBrindille"), None, None, false).unwrap();
            db.replace_decisions_actions(
                id,
                &[format!("décision {title}")],
                &[NewAction { owner: Some("Marie".into()), text: format!("action {title}"), ..Default::default() }],
            )
            .unwrap();
        }
        db.set_confidential("conf", true).unwrap();
        let call = |name: &str, args: Value| call_tool(&db, name, &args);
        let found = call("search_meetings", json!({"query": "Brindille"})).unwrap().to_string();
        assert!(found.contains("Daily ORION") && !found.contains("Point RH"), "{found}");
        for tool in ["get_meeting", "get_transcript", "get_report"] {
            let conf = call(tool, json!({"id": "conf"})).unwrap_err().to_string();
            let absent = call(tool, json!({"id": "n-existe-pas"})).unwrap_err().to_string();
            assert_eq!(conf, absent, "{tool}: no difference between confidential and missing");
            assert_eq!(conf, "réunion introuvable");
            assert!(call(tool, json!({"id": "pub"})).is_ok(), "{tool}");
        }
        let d = call("list_decisions", json!({})).unwrap().to_string();
        assert!(d.contains("Daily ORION") || d.contains("décision Daily"), "{d}");
        assert!(!d.contains("Point RH"), "{d}");
        let a = call("list_actions", json!({})).unwrap().to_string();
        assert!(a.contains("action Daily ORION") && !a.contains("action Point RH"), "{a}");

        let q = |origin: &str, query: &str| steno_core::model::Request {
            id: format!("r-{origin}"),
            meeting_id: Some("pub".into()),
            created_at: steno_core::now_iso(),
            origin: origin.into(),
            intent: "search".into(),
            query: query.into(),
            context_seconds: None,
            tier: "search".into(),
            status: "done".into(),
            started_at: None,
            finished_at: None,
            error: None,
            summary: None,
            answer_md: None,
            tools_used: vec![],
            project_id: None,
        };
        db.insert_request(&q("voice", "où est le verrou de créneau")).unwrap();
        db.insert_request(&q("hotkey", "question en aparté sur l'entretien annuel")).unwrap();
        let m = call("get_meeting", json!({"id": "pub"})).unwrap().to_string();
        assert!(m.contains("verrou de créneau"), "{m}");
        assert!(!m.contains("entretien annuel"), "requests made in an aside never come out: {m}");
    }

    /// A decision replaced in a meeting made confidential since reads as if that meeting did not
    /// exist, and a project's counters and dates do not give it away.
    #[test]
    fn confidential_replacements_and_counters_left_out() {
        let db = Db::open_in_memory().unwrap();
        let core = steno_core::core::Core::new(db.clone(), Default::default()).unwrap();
        let p = core.create_project("Orion").unwrap().project.id;
        for (id, title, day) in [("a", "Daily ORION", 10), ("b", "Point RH", 20), ("c", "Revue ORION", 15)] {
            let mut m = meeting(id, title);
            m.started_at = format!("2026-11-{day}T10:30:00+01:00");
            m.project_id = Some(p);
            db.insert_meeting(&m).unwrap();
        }
        db.replace_decisions_actions("a", &["Livrer le 12 mars".into(), "Garder Postgres".into()], &[]).unwrap();
        db.replace_decisions_actions(
            "b",
            &["Livrer le 19 mars".into()],
            &[NewAction { text: "Prévenir Inès".into(), ..Default::default() }],
        )
        .unwrap();
        let ids: Vec<i64> = db.decisions("a").unwrap().iter().map(|d| d.id).collect();
        db.set_replaced_decisions("b", &[ReplacedDecision { id: ids[0], by: "Livrer le 19 mars".into() }]).unwrap();
        db.set_replaced_decisions("c", &[ReplacedDecision { id: ids[1], by: "Passer à SQLite".into() }]).unwrap();
        let mut next = meeting("next", "Point RH");
        (next.status, next.started_at, next.project_id) = ("planned".into(), "2026-12-01T10:30:00+01:00".into(), Some(p));
        db.insert_meeting(&next).unwrap();
        let call = |name: &str, args: Value| call_tool(&db, name, &args).unwrap();
        let first = |v: &Value| v.as_array().unwrap().iter().find(|d| d["id"] == ids[0]).cloned();
        assert_eq!(first(&call("list_decisions", json!({}))["decisions"]).unwrap()["replaced_in"], "b", "public so far");

        core.set_confidential("b", true).unwrap();
        core.set_confidential("next", true).unwrap();
        for answer in [
            call("list_decisions", json!({"project": "Orion"}))["decisions"].clone(),
            call("get_meeting", json!({"id": "a"}))["decisions"].clone(),
        ] {
            let d = first(&answer).unwrap();
            assert_eq!((&d["replaced_in"], &d["replaced_by"]), (&Value::Null, &Value::Null), "{answer}");
            assert!(!answer.to_string().contains("19 mars"), "{answer}");
            assert!(answer.to_string().contains("Passer à SQLite"), "a public replacement still shows: {answer}");
        }
        // An answer that may quote it: kept for the user, not given.
        for (id, rev) in [("avant", 0), ("depuis", 1)] {
            db.insert_request(&steno_core::model::Request {
                id: id.into(),
                meeting_id: Some("a".into()),
                created_at: steno_core::now_iso(),
                origin: "voice".into(),
                intent: "search".into(),
                query: format!("question {id}"),
                context_seconds: None,
                tier: "search".into(),
                status: "done".into(),
                started_at: None,
                finished_at: None,
                error: None,
                summary: Some(format!("réponse {id}")),
                answer_md: Some(format!("réponse {id}")),
                tools_used: vec![],
                project_id: None,
            })
            .unwrap();
            db.set_request_context(id, p, rev).unwrap();
        }
        let requests = call("get_meeting", json!({"id": "a"}))["requests"].to_string();
        assert!(requests.contains("question avant") && !requests.contains("réponse avant"), "{requests}");
        assert!(requests.contains("réponse depuis"), "{requests}");
        let project = call("get_project", json!({"project": p}));
        assert!(first(&project["decisions"]).is_some() && !project.to_string().contains("19 mars"), "{project}");
        let list = call("list_projects", json!({}))["projects"].clone();
        assert_eq!((&list[0]["meeting_count"], &list[0]["open_actions"]), (&json!(2), &json!(0)), "{list}");
        assert_eq!(
            (&list[0]["last_meeting_at"], &list[0]["next_meeting_at"]),
            (&json!("2026-11-15T10:30:00+01:00"), &Value::Null),
            "{list}"
        );
    }

    #[test]
    fn projects_and_project_filter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("steno.db");
        let db = Db::open(&path).unwrap();
        let core = steno_core::core::Core::new(db.clone(), Default::default()).unwrap();
        let orion = core.create_project("Orion").unwrap().project.id;
        let rh = core.create_project("RH").unwrap().project.id;
        core.update_project(orion, "Orion", "Refonte de l'export.", None, None).unwrap();
        for (id, title, project) in [("o", "Daily ORION", orion), ("x", "Point libre", 0), ("r", "Point RH", rh)] {
            db.insert_meeting(&meeting(id, title)).unwrap();
            if project > 0 {
                core.set_meeting_project(id, Some(project)).unwrap();
            }
            db.save_report(id, &format!("# {title}\n\nBrindille"), None, None, false).unwrap();
            db.replace_decisions_actions(
                id,
                &[format!("décision {title}")],
                &[NewAction { text: format!("action {title}"), ..Default::default() }],
            )
            .unwrap();
        }
        core.set_project_settings(rh, &steno_core::model::ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        let call = |name: &str, args: Value| call_tool(&db, name, &args);

        let list = call("list_projects", json!({})).unwrap().to_string();
        assert!(list.contains("Orion") && list.contains("Refonte de l'export.") && !list.contains("RH"), "{list}");
        // By id or name; a confidential project reads exactly like a missing one.
        let p = call("get_project", json!({"project": "orion"})).unwrap();
        assert_eq!(p["id"], orion);
        assert!(
            p["open_actions"].to_string().contains("action Daily ORION") && p["decisions"].to_string().contains("décision Daily ORION")
        );
        assert_eq!(call("get_project", json!({"project": orion})).unwrap()["name"], "Orion");
        for missing in [json!(rh), json!("RH"), json!(9999), json!("inconnu")] {
            assert_eq!(call("get_project", json!({"project": missing})).unwrap_err().to_string(), "projet introuvable");
        }
        // Even when its stored settings cannot be decoded; a public one says so.
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute("UPDATE projects SET repo_ids='{', connectors='{', agent='{' WHERE id=?1", [rh]).unwrap();
        for missing in [json!(rh), json!(rh.to_string()), json!("RH"), json!(9999)] {
            for tool in ["get_project", "list_actions", "list_decisions", "search_meetings"] {
                let err = call(tool, json!({"project": missing, "query": "Brindille"})).unwrap_err().to_string();
                assert_eq!(err, "projet introuvable", "{tool} {missing}");
            }
        }
        assert!(call("list_projects", json!({})).is_ok());
        raw.execute("UPDATE projects SET repo_ids='{' WHERE id=?1", [orion]).unwrap();
        let err = call("get_project", json!({"project": orion})).unwrap_err().to_string();
        assert!(err.contains("illisibles"), "{err}");
        raw.execute("UPDATE projects SET repo_ids=NULL WHERE id=?1", [orion]).unwrap();

        let found = call("search_meetings", json!({"query": "Brindille", "project": orion})).unwrap().to_string();
        assert!(found.contains("Daily ORION") && !found.contains("Point libre"), "{found}");
        assert!(call("search_meetings", json!({"query": "Brindille", "project": "RH"})).is_err());
        let d = call("list_decisions", json!({"project": "Orion"})).unwrap().to_string();
        assert!(d.contains("décision Daily ORION") && !d.contains("Point libre"), "{d}");
        let a = call("list_actions", json!({"project": orion})).unwrap().to_string();
        assert!(a.contains("action Daily ORION") && !a.contains("action Point libre"), "{a}");
    }

    /// Extracts are read-only through MCP, with the project filter: no aside sentence, and a
    /// confidential meeting or project reads as missing (its extracts were deleted anyway).
    #[test]
    fn extracts_with_project_filter() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("steno.db")).unwrap();
        let core = steno_core::core::Core::new(db.clone(), Default::default()).unwrap();
        let orion = core.create_project("Orion").unwrap().project.id;
        let mut ids = vec![];
        for (id, title) in [("o", "Daily ORION"), ("x", "Point libre"), ("c", "Point paie")] {
            db.insert_meeting(&meeting(id, title)).unwrap();
            let mut said = vec![];
            for (k, (text, private)) in
                [("Le lot Brindille part vendredi.", false), ("Entre nous, rien de sûr.", true)].into_iter().enumerate()
            {
                let t = 10.0 * k as f64;
                said.push(
                    db.insert_segment(&steno_core::db::NewSegment {
                        meeting_id: id.into(),
                        ts: format!("2026-11-26T10:0{k}:00+01:00"),
                        t0: Some(t),
                        t1: Some(t + 4.0),
                        channel: "them".into(),
                        speaker: "Eux".into(),
                        text: format!("{title} : {text}"),
                        private,
                        is_echo: false,
                    })
                    .unwrap(),
                );
            }
            // The aside sentence can never be saved in an extract.
            assert!(core.create_extract(id, &[said[1].id], None, None).is_err());
            ids.push(core.create_extract(id, &[said[0].id], None, Some(&format!("Extrait {title}"))).unwrap().id);
        }
        core.set_meeting_project("o", Some(orion)).unwrap();
        db.set_confidential("c", true).unwrap();
        let call = |args: Value| call_tool(&db, "list_extracts", &args);

        let all = call(json!({})).unwrap();
        let text = all.to_string();
        assert!(text.contains("Extrait Daily ORION") && text.contains("Extrait Point libre"), "{text}");
        assert!(!text.contains("Point paie") && !text.contains("Entre nous"), "{text}");
        assert_eq!(all["next_offset"], Value::Null);
        let only = call(json!({"project": "orion"})).unwrap();
        assert_eq!(only["extracts"].as_array().unwrap().len(), 1);
        assert_eq!(only["extracts"][0]["id"], ids[0]);
        assert_eq!(only["extracts"][0]["sentences"][0]["text"], "Daily ORION : Le lot Brindille part vendredi.");
        assert_eq!(call(json!({"meeting_id": "x"})).unwrap()["extracts"][0]["title"], "Extrait Point libre");
        assert_eq!(call(json!({"meeting_id": "c"})).unwrap_err().to_string(), "réunion introuvable");
        assert_eq!(call(json!({"meeting_id": "inconnue"})).unwrap_err().to_string(), "réunion introuvable");
        let page = call(json!({"limit": 1})).unwrap();
        assert_eq!(page["extracts"].as_array().unwrap().len(), 1);
        assert_eq!(page["next_offset"], 1);
    }

    /// The answers of the server to `input`, one per line.
    fn served(db: &Db, input: &[u8]) -> Vec<Value> {
        let mut output = Vec::new();
        serve_lines(db, &mut &input[..], &mut output).unwrap();
        String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn ping(id: usize) -> String {
        json!({"jsonrpc": "2.0", "id": id, "method": "ping"}).to_string()
    }

    /// A message over the line limit gets an error and the next one is read; so does one that is
    /// not UTF-8.
    #[test]
    fn an_over_long_message_is_refused_and_reading_goes_on() {
        let db = Db::open_in_memory().unwrap();
        let padded = |len: usize| {
            let head = r#"{"jsonrpc":"2.0","id":2,"method":"ping","params":{"pad":""#;
            format!("{head}{}\"}}}}", "x".repeat(len - head.len() - 3))
        };
        let (at_limit, over) = (padded(MAX_LINE_BYTES), padded(MAX_LINE_BYTES + 1));
        assert_eq!((at_limit.len(), over.len()), (MAX_LINE_BYTES, MAX_LINE_BYTES + 1));
        let input = format!("{}\n{over}\n\n{at_limit}\r\n", ping(1)).into_bytes();
        let input = [input, b"\xff\xfe\n".to_vec(), format!("{}\n", ping(3)).into_bytes()].concat();
        let answers = served(&db, &input);
        assert_eq!(answers.len(), 5, "{answers:?}");
        assert_eq!(answers[0]["id"], 1);
        assert_eq!(answers[1]["error"]["code"], -32600);
        assert_eq!(answers[1]["id"], Value::Null);
        assert_eq!(answers[1]["error"]["message"], "message trop long (plus de 1 Mo)");
        assert_eq!((answers[2]["id"].clone(), answers[2]["result"].clone()), (json!(2), json!({})), "a message at the limit is read");
        assert_eq!(answers[3]["error"]["code"], -32700);
        assert_eq!(answers[4]["id"], 3);
    }

    /// MCP 2025-06-18 has no JSON-RPC batches: an array gets a single error, whatever it holds,
    /// and the next line is read.
    #[test]
    fn batches_are_refused() {
        let db = Db::open_in_memory().unwrap();
        let input = format!("[{}]\n[]\n{}\n", ping(1), ping(2));
        let answers = served(&db, input.as_bytes());
        assert_eq!(answers.len(), 3, "{answers:?}");
        for refused in &answers[..2] {
            assert_eq!(refused["error"]["code"], -32600, "{refused}");
            assert_eq!(refused["id"], Value::Null);
            assert_eq!(refused["error"]["message"], "lots de messages non pris en charge");
        }
        assert_eq!((answers[2]["id"].clone(), answers[2]["result"].clone()), (json!(2), json!({})));
    }

    /// A response from the client (to a request of the server) is never answered; a message that
    /// is neither a request, a notification nor a response is an invalid request.
    #[test]
    fn responses_are_not_answered() {
        let db = Db::open_in_memory().unwrap();
        assert!(handle(&db, &json!({"jsonrpc":"2.0","id":14,"result":{}})).is_none());
        assert!(handle(&db, &json!({"jsonrpc":"2.0","id":14,"error":{"code":-1,"message":"non"}})).is_none());
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":15})).unwrap();
        assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(15), json!(-32600)), "{r}");
        let r = handle(&db, &json!({"jsonrpc":"2.0","id":16,"method":42})).unwrap();
        assert_eq!(r["error"]["code"], -32600, "{r}");
    }

    /// `initialize` answers the version asked for only when the server implements it, its own
    /// otherwise: the client then decides whether to go on.
    #[test]
    fn initialize_answers_a_supported_version() {
        let db = Db::open_in_memory().unwrap();
        let init = |params: Value| {
            handle(&db, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":params})).unwrap()["result"]["protocolVersion"]
                .clone()
        };
        assert_eq!(init(json!({"protocolVersion": "2025-06-18"})), "2025-06-18");
        for asked in
            [json!({"protocolVersion": "2099-01-01"}), json!({"protocolVersion": "2024-11-05"}), json!({"protocolVersion": 3}), json!({})]
        {
            assert_eq!(init(asked.clone()), PROTOCOL, "{asked}");
        }
    }

    #[test]
    fn tool_arguments_are_bounded_single_lines() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
        let search = |query: &str| {
            let msg =
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_meetings","arguments":{"query": query}}});
            handle(&db, &msg).unwrap()["result"].clone()
        };
        assert_eq!(search(&"é".repeat(MAX_ARG_CHARS))["isError"], false, "at the limit");
        let over = "é".repeat(MAX_ARG_CHARS + 1);
        let refused = search(&over);
        assert_eq!(refused["isError"], true);
        assert_eq!(refused["content"][0]["text"], format!("Erreur : argument trop long (plus de {MAX_ARG_CHARS} caractères)"));
        assert_eq!(
            checked_args(json!({"query": "Daily\nORION\u{1b}[2J", "include_archived": true})).unwrap(),
            json!({"query": "Daily ORION [2J", "include_archived": true})
        );
        assert_eq!(checked_args(json!({"id": "é".repeat(MAX_ARG_CHARS)})).unwrap()["id"].as_str().unwrap().chars().count(), MAX_ARG_CHARS);
        assert!(checked_args(json!({"id": "é".repeat(MAX_ARG_CHARS + 1)})).is_err());
    }

    /// A query with no searchable word is refused instead of listing the latest meetings; a date
    /// filter still lists by date.
    #[test]
    fn a_query_without_search_terms_is_refused() {
        let db = Db::open_in_memory().unwrap();
        db.insert_meeting(&meeting("pub", "Daily ORION")).unwrap();
        let search = |arguments: Value| {
            let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_meetings","arguments":arguments}});
            handle(&db, &msg).unwrap()["result"].clone()
        };
        for query in ["???", "++", ""] {
            let refused = search(json!({"query": query}));
            assert_eq!(refused["isError"], true, "a query without a searchable word must be refused: {query:?}");
        }
        assert_eq!(search(json!({}))["isError"], true, "a missing query must be refused");
        let listed = search(json!({"query": "", "from": "2000-01-01"}));
        assert_eq!(listed["isError"], false, "a date filter lists by date: {listed}");
        assert!(listed.to_string().contains("Daily ORION"), "{listed}");
    }
}

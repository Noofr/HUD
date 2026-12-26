//! One answer that goes on for as long as a page shows something: `GET /api/live?topic=state&topic=media%3Ffrom%3DPC`.
//! A topic is written as its own address after `/api/`. Each is sent once, then whenever it changed, one JSON object a line.

use crate::api::{json_resp, not_found, query_all, AppState};
use crate::features::{find, Body, Forbidden, Source};
use crate::runtime::stopped;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use futures_util::stream;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// After this long without a word an empty line says that the HUD is still there.
const QUIET: Duration = Duration::from_secs(10);
const MAX_TOPICS: usize = 40;

#[derive(Serialize)]
struct Line<'a> {
    t: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    s: Option<u16>,
    v: &'a Value,
}

pub(crate) fn open(core: &Arc<AppState>, query: &str) -> Response {
    let asked: BTreeSet<String> = query_all(query, "topic").collect();
    if asked.len() > MAX_TOPICS {
        return json_resp(400, json!({"error": "too many topics"}));
    }
    let mut sources = Vec::new();
    for topic in asked {
        let (path, query) = topic.split_once('?').unwrap_or((&topic, ""));
        match find(&core.features, path, query) {
            Err(Forbidden) => return json_resp(403, json!({"error": "forbidden"})),
            Ok(Some(s)) if s.topic.live.is_some() => sources.push((topic, s)),
            Ok(_) => return not_found(),
        }
    }
    if sources.is_empty() {
        return not_found();
    }
    let (tx, rx) = mpsc::channel(8);
    for (name, source) in sources {
        // each on its own: a slow player or peer must not delay a request
        let (core, tx, stop) = (core.clone(), tx.clone(), core.stop.subscribe());
        tokio::spawn(async move {
            tokio::select! {
                _ = stopped(stop) => {}
                _ = tx.closed() => {}
                _ = follow(&core, &name, &source, &tx) => {}
            }
        });
    }
    let lines = stream::unfold((rx, core.stop.subscribe()), |(mut rx, stop)| async move {
        let line = tokio::select! {
            _ = stopped(stop.clone()) => return None,
            line = tokio::time::timeout(QUIET, rx.recv()) => line.unwrap_or_else(|_| Some("\n".to_string()))?,
        };
        Some((Ok::<_, Infallible>(line), (rx, stop)))
    });
    let mut resp = Response::new(axum::body::Body::from_stream(lines));
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-ndjson"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // without it WebKit holds the first bytes back to guess what they are
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    resp
}

/// Reads one topic again and again. Compared with what was sent last, so small steps add up.
async fn follow(core: &Arc<AppState>, name: &str, source: &Source, tx: &mpsc::Sender<String>) {
    let Some(every) = source.topic.live else { return };
    let mut news = source.news(core);
    let mut sent: Option<(u16, Value, Instant)> = None;
    loop {
        let reply = source.read(core).await;
        let at = Instant::now();
        if let Body::Json(v) = reply.body {
            let no_news = sent.as_ref().is_some_and(|(status, old, then)| {
                *status == reply.status && (source.topic.same)(old, &v, (at - *then).as_secs_f64())
            });
            if !no_news {
                let line = Line { t: name, s: (reply.status != 200).then_some(reply.status), v: &v };
                let Ok(line) = serde_json::to_string(&line) else { return };
                if tx.send(line + "\n").await.is_err() {
                    return;
                }
                sent = Some((reply.status, v, at));
            }
        }
        let told = news.as_ref().is_some_and(|n| *n.borrow() > 0);
        tokio::select! {
            _ = tokio::time::sleep(source.topic.told.filter(|_| told).unwrap_or(every)) => {}
            Some(Ok(())) = async { Some(news.as_mut()?.changed().await) } => {}
        }
    }
}

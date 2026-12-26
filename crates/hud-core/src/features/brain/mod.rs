//! The Brain: the projects as a graph, and what changes in their folders.

pub mod fswatch;
pub mod graph;

use super::{Ask, Feature, Reply, Topic};
use crate::api::{blocking, AppState};
use async_trait::async_trait;
use graph::{Graph, GraphSession};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Brain(pub Option<Arc<Mutex<Graph>>>);

#[async_trait]
impl Feature for Brain {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic::new("graph", "graph", Duration::from_secs(2))] }
    }

    async fn read(&self, _topic: &str, ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let Some(graph) = self.0.clone() else { return Reply::not_found() };
        let (c, now, have) = (core.clone(), ask.now, ask.get("have").unwrap_or_default());
        let v = blocking(move || {
            // Copy what the graph needs, then drop the tracker lock before the slow folder walks.
            let sessions: Vec<GraphSession> = c.lock_tracker().transcripts().map(GraphSession::from).collect();
            let hidden = c.cfg().ui.hidden.clone();
            let mut graph = graph.lock().unwrap_or_else(|e| e.into_inner());
            graph.hide(&hidden);
            graph.changes(&sessions, now, &have)
        });
        Reply::found(v.await)
    }
}

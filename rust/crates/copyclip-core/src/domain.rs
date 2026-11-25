//! A set of devices that mirror each other without our help (Samsung Continuity).
//!
//! NOTE: The hub writes to one member, the representative, and the domain checks that propagation actually happens.
//! NOTE: After `fail_threshold` unconfirmed writes in a row it falls back to writing every member directly.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::model::now;
use crate::node::ClipboardNode;

const LOG: &str = "copyclip.domain";

struct Probe {
    sha: String,
    written_to: String,
    at: f64,
}

struct State {
    healthy: bool,
    misses: u32,
    probe: Option<Probe>,
}

pub struct SyncDomain {
    pub name: String,
    /// Preference order: the first writable member is the preferred representative.
    pub members: Vec<Arc<dyn ClipboardNode>>,
    pub grace_s: f64,
    pub fail_threshold: u32,
    state: Mutex<State>,
}

impl SyncDomain {
    pub fn new(name: impl Into<String>, members: Vec<Arc<dyn ClipboardNode>>, grace_s: f64, fail_threshold: u32) -> Self {
        assert!(!members.is_empty(), "a sync domain needs at least one member");
        SyncDomain { name: name.into(), members, grace_s, fail_threshold, state: Mutex::new(State { healthy: true, misses: 0, probe: None }) }
    }

    pub fn healthy(&self) -> bool {
        self.state.lock().unwrap().healthy
    }

    pub fn contains(&self, node: &str) -> bool {
        self.members.iter().any(|m| m.name() == node)
    }

    /// A connected and unlocked member first, else a connected one that parks the write until unlock.
    pub fn representative(&self) -> Option<Arc<dyn ClipboardNode>> {
        self.members.iter().find(|m| m.writable()).or_else(|| self.members.iter().find(|m| m.available())).cloned()
    }

    /// Healthy: exactly the representative. Degraded: every reachable member.
    pub fn write_targets(&self) -> Vec<Arc<dyn ClipboardNode>> {
        if self.healthy() {
            self.representative().into_iter().collect()
        } else {
            self.members.iter().filter(|m| m.available()).cloned().collect()
        }
    }

    pub fn note_write(&self, sha: &str, target: &str) {
        if self.members.len() < 2 || !self.members.iter().any(|m| m.name() != target && m.available()) {
            return;
        }
        self.state.lock().unwrap().probe = Some(Probe { sha: sha.into(), written_to: target.into(), at: now() });
    }

    pub fn note_observed(&self, sha: &str, node: &str) {
        let mut st = self.state.lock().unwrap();
        let matches = st.probe.as_ref().is_some_and(|p| p.sha == sha && p.written_to != node);
        if !matches {
            return;
        }
        st.probe = None;
        st.misses = 0;
        if !st.healthy {
            st.healthy = true;
            log::info!(target: LOG, "[{}] Continuity propagation confirmed; back to single-target writes", self.name);
            return;
        }
        log::debug!(target: LOG, "[{}] Continuity confirmed via {node}", self.name);
    }

    /// A change on another member inside the grace window counts as propagation, even without a hash.
    pub fn note_stamp(&self, node: &str) {
        let mut st = self.state.lock().unwrap();
        let ok = st.probe.as_ref().is_some_and(|p| p.written_to != node && now() - p.at <= self.grace_s);
        if !ok {
            return;
        }
        st.probe = None;
        st.misses = 0;
        if !st.healthy {
            st.healthy = true;
            log::info!(target: LOG, "[{}] Continuity propagation confirmed; back to single-target writes", self.name);
        }
    }

    /// One member reads clip content. Degraded: all of them read.
    pub fn apply_modes(&self) {
        let degraded = !self.healthy();
        let rep = self.representative();
        for m in &self.members {
            if !m.available() || !m.supports_modes() {
                continue;
            }
            let full = degraded || rep.as_ref().is_some_and(|r| r.name() == m.name());
            m.set_mode(if full { "full" } else { "stamp" });
        }
    }

    /// Expire an unconfirmed probe. The hub calls this every tick.
    pub fn tick(&self) {
        let mut st = self.state.lock().unwrap();
        let expired = st.probe.as_ref().is_some_and(|p| now() - p.at > self.grace_s);
        if !expired {
            return;
        }
        st.probe = None;
        st.misses += 1;
        let misses = st.misses;
        if st.healthy && misses >= self.fail_threshold {
            st.healthy = false;
            log::warn!(target: LOG, "[{}] Continuity has not propagated {misses} writes in a row; switching to direct writes to every member", self.name);
            return;
        }
        log::debug!(target: LOG, "[{}] Continuity probe missed ({misses}/{})", self.name, self.fail_threshold);
    }

    pub fn status(&self) -> Value {
        let rep = self.representative();
        let members: serde_json::Map<String, Value> =
            self.members.iter().map(|m| (m.name().to_string(), json!({"available": m.available(), "locked": m.locked()}))).collect();
        json!({
            "domain": self.name,
            "healthy": self.healthy(),
            "representative": rep.map(|r| r.name().to_string()),
            "members": members,
        })
    }
}

//! Loop prevention across any number of nodes: which nodes already hold which clip.
//!
//! NOTE: One copy can surface three times (the source, its Samsung sibling 2.5 s later, our own write), so delivery is tracked per (hash, node).
//! NOTE: Entries expire a TTL after first sighting, because re-copying the same text later is a real user action.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::model::now;

struct Entry {
    origin: String,
    first_seen: f64,
    last_seen: f64,
    delivered_to: HashSet<String>,
}

pub struct RecentClips {
    pub ttl: f64,
    pub max_entries: usize,
    entries: Mutex<HashMap<String, Entry>>,
}

impl RecentClips {
    pub fn new(ttl: f64) -> Self {
        RecentClips { ttl, max_entries: 512, entries: Mutex::new(HashMap::new()) }
    }

    fn prune(&self, map: &mut HashMap<String, Entry>, at: f64) {
        if map.len() > self.max_entries {
            let mut by_age: Vec<(String, f64)> = map.iter().map(|(k, e)| (k.clone(), e.first_seen)).collect();
            by_age.sort_by(|a, b| a.1.total_cmp(&b.1));
            let excess = map.len() - self.max_entries;
            for (k, _) in by_age.into_iter().take(excess) {
                map.remove(&k);
            }
        }
        map.retain(|_, e| at - e.first_seen <= self.ttl);
    }

    /// Record that `node` holds this clip. True when the hash was never seen before.
    pub fn observe(&self, sha: &str, node: &str) -> bool {
        self.observe_at(sha, node, now())
    }

    pub fn observe_at(&self, sha: &str, node: &str, at: f64) -> bool {
        let mut map = self.entries.lock().unwrap();
        self.prune(&mut map, at);
        match map.get_mut(sha) {
            None => {
                map.insert(sha.into(), Entry { origin: node.into(), first_seen: at, last_seen: at, delivered_to: HashSet::from([node.to_string()]) });
                true
            }
            Some(e) => {
                e.last_seen = at;
                e.delivered_to.insert(node.into());
                false
            }
        }
    }

    /// False when `node` already holds this clip.
    pub fn should_deliver(&self, sha: &str, node: &str) -> bool {
        self.should_deliver_at(sha, node, now())
    }

    pub fn should_deliver_at(&self, sha: &str, node: &str, at: f64) -> bool {
        let mut map = self.entries.lock().unwrap();
        self.prune(&mut map, at);
        map.get(sha).map(|e| !e.delivered_to.contains(node)).unwrap_or(true)
    }

    pub fn mark_delivered(&self, sha: &str, node: &str) {
        self.mark_delivered_at(sha, node, now())
    }

    pub fn mark_delivered_at(&self, sha: &str, node: &str, at: f64) {
        let mut map = self.entries.lock().unwrap();
        match map.get_mut(sha) {
            None => {
                map.insert(sha.into(), Entry { origin: node.into(), first_seen: at, last_seen: at, delivered_to: HashSet::from([node.to_string()]) });
            }
            Some(e) => {
                e.last_seen = at;
                e.delivered_to.insert(node.into());
            }
        }
    }

    /// True when `node` already held this clip and announces it again after `min_interval_s`.
    pub fn is_recopy(&self, sha: &str, node: &str, min_interval_s: f64) -> bool {
        self.is_recopy_at(sha, node, min_interval_s, now())
    }

    pub fn is_recopy_at(&self, sha: &str, node: &str, min_interval_s: f64, at: f64) -> bool {
        let map = self.entries.lock().unwrap();
        map.get(sha)
            .map(|e| (e.origin == node || e.delivered_to.contains(node)) && at - e.last_seen >= min_interval_s)
            .unwrap_or(false)
    }

    /// Forget every holder except `source`, so the others receive the clip again.
    pub fn prepare_for_redelivery(&self, sha: &str, source: &str) {
        self.prepare_for_redelivery_at(sha, source, now())
    }

    pub fn prepare_for_redelivery_at(&self, sha: &str, source: &str, at: f64) {
        if let Some(e) = self.entries.lock().unwrap().get_mut(sha) {
            e.last_seen = at;
            e.origin = source.into();
            e.delivered_to = HashSet::from([source.to_string()]);
        }
    }

    pub fn origin_of(&self, sha: &str) -> Option<String> {
        self.entries.lock().unwrap().get(sha).map(|e| e.origin.clone())
    }

    pub fn known(&self, sha: &str) -> bool {
        self.known_at(sha, now())
    }

    pub fn known_at(&self, sha: &str, at: f64) -> bool {
        let mut map = self.entries.lock().unwrap();
        self.prune(&mut map, at);
        map.contains_key(sha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_node_delivery_and_ttl_from_first_sighting() {
        let d = RecentClips::new(90.0);
        assert!(d.observe_at("h", "phone", 0.0));
        assert!(!d.observe_at("h", "tab", 1.0));
        assert!(!d.should_deliver_at("h", "phone", 2.0));
        assert!(d.should_deliver_at("h", "laptop", 2.0));
        d.mark_delivered_at("h", "laptop", 80.0);
        // TTL counts from first sighting, so later activity does not extend it.
        assert!(d.should_deliver_at("h", "laptop", 91.0));
    }

    #[test]
    fn recopy_needs_a_holder_and_a_pause() {
        let d = RecentClips::new(90.0);
        d.observe_at("h", "laptop", 0.0);
        assert!(!d.is_recopy_at("h", "laptop", 0.3, 0.1));
        assert!(d.is_recopy_at("h", "laptop", 0.3, 0.5));
        assert!(!d.is_recopy_at("h", "phone", 0.3, 0.5));
        d.prepare_for_redelivery_at("h", "laptop", 0.5);
        assert!(d.should_deliver_at("h", "phone", 0.6));
    }

    #[test]
    fn hard_cap_drops_oldest() {
        let mut d = RecentClips::new(1e9);
        d.max_entries = 3;
        for i in 0..5 {
            d.observe_at(&format!("h{i}"), "n", i as f64);
        }
        assert!(!d.known_at("h0", 10.0));
        assert!(d.known_at("h4", 10.0));
    }
}

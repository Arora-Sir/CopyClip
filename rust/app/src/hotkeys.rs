//! Global hotkeys: registers the configured keys, runs their actions and reports the state of each.
//!
//! NOTE: The Windows callback only passes a registration id to a worker thread. The worker applies the debounce and rate limit, then calls the same Service methods the API uses, so a key press grants no power the API does not already have.
//! NOTE: Registration ids only ever grow, so a press that was queued before a settings change finds no binding and is dropped.
//! NOTE: Nothing here logs or stores key presses. Only the action id and its result are recorded.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};

use copyclip_core::hotkeys::{self, Binding, Decision, Limiter, Risk};
use copyclip_platform::hotkey::{HotkeyHost, RegState, Registration};
use serde_json::{json, Map, Value};

use crate::service::Service;

const LOG: &str = "copyclip.hotkeys";

#[derive(Clone)]
struct BindingStatus {
    id: String,
    keys: String,
    action: String,
    state: &'static str,
    detail: String,
}

impl BindingStatus {
    fn to_value(&self) -> Value {
        json!({"id": self.id, "keys": self.keys, "action": self.action, "state": self.state, "detail": self.detail})
    }
}

#[derive(Default)]
struct Table {
    enabled: bool,
    allow_egress: bool,
    live: HashMap<i32, Binding>,
    statuses: Vec<BindingStatus>,
    last: Option<Value>,
}

pub struct Manager {
    host: HotkeyHost,
    table: Arc<Mutex<Table>>,
    next_id: AtomicI32,
}

static MANAGER: OnceLock<Manager> = OnceLock::new();

/// Start the hotkey thread and register what the config asks for. Called once, from the tray shell. A failure leaves hotkeys off and never stops sync.
pub fn start(service: Arc<Service>) {
    let table = Arc::new(Mutex::new(Table::default()));
    let (tx, rx) = mpsc::channel::<i32>();
    let host = match HotkeyHost::start(move |id| {
        let _ = tx.send(id);
    }) {
        Ok(h) => h,
        Err(e) => {
            log::error!(target: LOG, "the hotkey thread could not start, hotkeys are off: {e}");
            return;
        }
    };
    let (t2, s2) = (table.clone(), service.clone());
    let spawned = std::thread::Builder::new().name("copyclip-hotkey-worker".into()).spawn(move || worker(rx, t2, s2));
    if let Err(e) = spawned {
        log::error!(target: LOG, "the hotkey worker could not start, hotkeys are off: {e}");
        return;
    }
    let manager = Manager { host, table, next_id: AtomicI32::new(1) };
    let cfg = copyclip_core::config::load_config(&service.config_path, false).unwrap_or_default();
    manager.apply(cfg.get("hotkeys"));
    let _ = MANAGER.set(manager);
}

pub fn available() -> bool {
    MANAGER.get().is_some()
}

/// Register the settings value `hotkeys` (or the defaults when None) as one step. Returns once Windows has answered for every key.
pub fn apply(value: Option<&Value>) {
    if let Some(m) = MANAGER.get() {
        m.apply(value);
    }
}

pub fn statuses() -> Vec<Value> {
    MANAGER.get().map(|m| m.table.lock().unwrap().statuses.iter().map(BindingStatus::to_value).collect()).unwrap_or_default()
}

pub fn last() -> Value {
    MANAGER.get().and_then(|m| m.table.lock().unwrap().last.clone()).unwrap_or(Value::Null)
}

/// A short summary for /api/status.
pub fn summary() -> Value {
    let Some(m) = MANAGER.get() else { return json!({"available": false}) };
    let t = m.table.lock().unwrap();
    let count = |s: &str| t.statuses.iter().filter(|x| x.state == s).count();
    json!({"available": true, "enabled": t.enabled, "registered": count("registered"), "conflicts": count("conflict"), "invalid": count("invalid") + count("failed"), "last": t.last})
}

impl Manager {
    fn apply(&self, value: Option<&Value>) {
        let (cfg, problems) = hotkeys::parse_config(value);
        let mut regs = Vec::new();
        let mut pending: Vec<(i32, Binding)> = Vec::new();
        if cfg.enabled {
            for b in &cfg.bindings {
                let id = self.next_id.fetch_add(1, Ordering::Relaxed);
                regs.push(Registration { id, modifiers: b.keys.modifiers(), vk: b.keys.vk });
                pending.push((id, b.clone()));
            }
        }
        let results: HashMap<i32, RegState> = self.host.apply(regs).into_iter().collect();
        let mut statuses = Vec::new();
        let mut live = HashMap::new();
        for (id, b) in pending {
            let (state, detail) = match results.get(&id) {
                Some(RegState::Registered) => {
                    live.insert(id, b.clone());
                    ("registered", String::new())
                }
                Some(RegState::Conflict) => ("conflict", "another program or Windows already uses this key".to_string()),
                Some(RegState::Failed(code)) => ("failed", format!("Windows refused the key (error {code})")),
                None => ("failed", "no answer from the hotkey thread".to_string()),
            };
            statuses.push(BindingStatus { id: b.id.clone(), keys: b.keys.canonical(), action: b.action.clone(), state, detail });
        }
        if !cfg.enabled {
            statuses = cfg
                .bindings
                .iter()
                .map(|b| BindingStatus {
                    id: b.id.clone(),
                    keys: b.keys.canonical(),
                    action: b.action.clone(),
                    state: "disabled",
                    detail: "hotkeys are turned off".into(),
                })
                .collect();
        }
        for p in problems {
            log::warn!(target: LOG, "hotkey setting ignored: {p}");
            statuses.push(BindingStatus { id: String::new(), keys: String::new(), action: String::new(), state: "invalid", detail: p });
        }
        let registered = live.len();
        let conflicts = statuses.iter().filter(|s| s.state == "conflict").count();
        let mut t = self.table.lock().unwrap();
        t.enabled = cfg.enabled;
        t.allow_egress = cfg.allow_egress;
        t.live = live;
        t.statuses = statuses;
        drop(t);
        log::info!(target: LOG, "hotkeys {}: {registered} registered, {conflicts} in conflict", if cfg.enabled { "on" } else { "off" });
    }
}

fn worker(rx: mpsc::Receiver<i32>, table: Arc<Mutex<Table>>, service: Arc<Service>) {
    let mut limiter = Limiter::default();
    let clock = std::time::Instant::now();
    for id in rx {
        let (binding, allow_egress) = {
            let t = table.lock().unwrap();
            match t.live.get(&id) {
                Some(b) if t.enabled => (b.clone(), t.allow_egress),
                _ => continue,
            }
        };
        match limiter.allow(&binding.id, clock.elapsed().as_secs_f64()) {
            Decision::Run => {}
            Decision::Debounced => continue,
            Decision::RateLimited => {
                log::warn!(target: LOG, "too many hotkey presses, ignoring {}", binding.id);
                continue;
            }
        }
        let outcome = run_action(&service, &binding, allow_egress);
        let (ok, message) = match outcome {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        };
        if ok {
            log::info!(target: LOG, "hotkey {} ran {}: {message}", binding.id, binding.action);
        } else {
            log::warn!(target: LOG, "hotkey {} could not run {}: {message}", binding.id, binding.action);
        }
        table.lock().unwrap().last = Some(json!({"id": binding.id, "action": binding.action, "ok": ok, "message": message, "ts": copyclip_core::model::now()}));
        crate::gui::refresh();
    }
}

fn run_action(service: &Arc<Service>, b: &Binding, allow_egress: bool) -> Result<String, String> {
    let def = hotkeys::action(&b.action).ok_or_else(|| format!("unknown action {}", b.action))?;
    // NOTE: Checked again at run time, so a setting that changed after registration cannot leave a stale Egress key active.
    if def.risk == Risk::Egress && !allow_egress {
        return Err("sending to devices is not allowed by the hotkey settings".into());
    }
    let args: &Map<String, Value> = &b.args;
    match b.action.as_str() {
        "open" => {
            let route = args.get("route").and_then(Value::as_str).unwrap_or("overview");
            crate::gui::open_window(route);
            Ok(format!("opened {route}"))
        }
        "flyout" => {
            crate::gui::toggle_flyout();
            Ok("flyout toggled".into())
        }
        "pause-toggle" => {
            let pause = !service.hub.paused();
            service.set_paused(pause, None).map_err(|e| e.message)?;
            Ok(if pause { "sync paused" } else { "sync resumed" }.into())
        }
        "pause" => {
            let minutes = args.get("minutes").and_then(Value::as_u64).unwrap_or(15);
            service.set_paused(true, Some(minutes as f64)).map_err(|e| e.message)?;
            Ok(format!("sync paused for {minutes} min"))
        }
        "send-clipboard" => {
            let r = service.send_clipboard().map_err(|e| e.message)?;
            Ok(format!("sent {} characters", r["sent"]))
        }
        other => Err(format!("unknown action {other}")),
    }
}

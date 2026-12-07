//! Global hotkey bindings: the key parser, the action registry, validation and the dispatch limiter.
//!
//! NOTE: A binding only chooses a key for a fixed, built in action. There is no action that runs a program or a command (docs/rust/HOTKEYS-AND-SHARE-PLAN.md).
//! NOTE: Nothing here touches Windows, so every rule is testable anywhere. The platform crate registers the keys and the app crate runs the actions.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{json, Map, Value};

pub const MAX_BINDINGS: usize = 32;
pub const ROUTES: [&str; 5] = ["overview", "devices", "activity", "logs", "settings"];
/// Per binding debounce and the cap on actions over any one second, so a stuck or injected key cannot flood the hub.
pub const DEBOUNCE_S: f64 = 0.3;
pub const MAX_PER_SECOND: usize = 5;

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

/// How much a binding can affect. Disruptive actions (quit, restart, rotate the key) are not in the registry at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Navigate,
    Local,
    Egress,
}

impl Risk {
    pub fn name(self) -> &'static str {
        match self {
            Risk::Navigate => "navigate",
            Risk::Local => "local",
            Risk::Egress => "egress",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ActionDef {
    pub id: &'static str,
    pub label: &'static str,
    pub risk: Risk,
}

pub const ACTIONS: [ActionDef; 5] = [
    ActionDef { id: "open", label: "Open a window", risk: Risk::Navigate },
    ActionDef { id: "flyout", label: "Show or hide the quick flyout", risk: Risk::Navigate },
    ActionDef { id: "pause-toggle", label: "Pause or resume sync", risk: Risk::Local },
    ActionDef { id: "pause", label: "Pause sync for some minutes", risk: Risk::Local },
    ActionDef { id: "send-clipboard", label: "Send the current clipboard to devices", risk: Risk::Egress },
];

pub fn action(id: &str) -> Option<&'static ActionDef> {
    ACTIONS.iter().find(|a| a.id == id)
}

// ---------------------------------------------------------------------------- keys

const NAMED_KEYS: [(&str, u32); 14] = [
    ("Space", 0x20),
    ("Up", 0x26),
    ("Down", 0x28),
    ("Left", 0x25),
    ("Right", 0x27),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Backspace", 0x08),
    ("Enter", 0x0D),
    ("Tab", 0x09),
];

/// Combinations the shell or the system owns. Windows has the final word at registration time, this list gives a clear message first.
const DENIED: [&str; 12] =
    ["Win+L", "Win+V", "Win+D", "Win+E", "Win+R", "Win+Space", "Shift+Win+S", "Shift+Win+V", "Alt+F4", "Ctrl+Alt+Delete", "Alt+Tab", "Win+Tab"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Accelerator {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
}

fn key_name(vk: u32) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if (0x70..=0x87).contains(&vk) {
        return Some(format!("F{}", vk - 0x6F));
    }
    NAMED_KEYS.iter().find(|(_, v)| *v == vk).map(|(n, _)| n.to_string())
}

fn key_from_name(name: &str) -> Option<u32> {
    let up = name.to_ascii_uppercase();
    let b = up.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
        return Some(b[0] as u32);
    }
    if let Some(n) = up.strip_prefix('F').and_then(|d| d.parse::<u32>().ok()) {
        if (1..=24).contains(&n) && up[1..].bytes().all(|c| c.is_ascii_digit()) {
            return Some(0x6F + n);
        }
    }
    let alias = match up.as_str() {
        "PGUP" => "PAGEUP",
        "PGDN" | "PGDOWN" => "PAGEDOWN",
        "DEL" => "DELETE",
        "INS" => "INSERT",
        "RETURN" => "ENTER",
        other => other,
    };
    NAMED_KEYS.iter().find(|(n, _)| n.to_ascii_uppercase() == alias).map(|(_, v)| *v)
}

impl Accelerator {
    /// Parse text such as `ctrl + alt + a`. Case, spacing and common aliases are forgiven, the result has one canonical spelling.
    pub fn parse(text: &str) -> Result<Accelerator, String> {
        let mut acc = Accelerator { ctrl: false, alt: false, shift: false, win: false, vk: 0 };
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(format!("{text:?} is not a key combination such as Ctrl+Alt+A"));
        }
        let (key, mods) = parts.split_last().ok_or_else(|| "the key combination is empty".to_string())?;
        for m in mods {
            let slot = match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut acc.ctrl,
                "alt" => &mut acc.alt,
                "shift" => &mut acc.shift,
                "win" | "windows" | "super" | "meta" => &mut acc.win,
                _ => return Err(format!("{m:?} is not a modifier, use Ctrl, Alt, Shift or Win")),
            };
            if *slot {
                return Err(format!("{m:?} is listed twice"));
            }
            *slot = true;
        }
        acc.vk = key_from_name(key).ok_or_else(|| format!("{key:?} is not a key CopyClip can bind"))?;
        Ok(acc)
    }

    pub fn canonical(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift"), (self.win, "Win")] {
            if on {
                s.push_str(name);
                s.push('+');
            }
        }
        s.push_str(&key_name(self.vk).unwrap_or_default());
        s
    }

    pub fn modifiers(&self) -> u32 {
        (if self.ctrl { MOD_CONTROL } else { 0 })
            | (if self.alt { MOD_ALT } else { 0 })
            | (if self.shift { MOD_SHIFT } else { 0 })
            | (if self.win { MOD_WIN } else { 0 })
    }

    fn modifier_count(&self) -> usize {
        [self.ctrl, self.alt, self.shift, self.win].iter().filter(|m| **m).count()
    }

    /// A key that would swallow normal typing or editing everywhere is refused. Win alone is enough, a function key needs one modifier, anything else needs two.
    pub fn check_rules(&self) -> Result<(), String> {
        let canon = self.canonical();
        if DENIED.contains(&canon.as_str()) {
            return Err(format!("{canon} is reserved by Windows"));
        }
        let function_key = (0x70..=0x87).contains(&self.vk);
        let enough = self.win || (function_key && self.modifier_count() >= 1) || self.modifier_count() >= 2;
        if !enough {
            return Err(format!("{canon} would interfere with normal typing, use at least two modifiers such as Ctrl+Alt, or the Win key"));
        }
        Ok(())
    }
}

// ----------------------------------------------------------------------- bindings

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub id: String,
    pub keys: Accelerator,
    pub action: String,
    pub args: Map<String, Value>,
}

impl Binding {
    pub fn to_value(&self) -> Value {
        let mut m = json!({"id": self.id, "keys": self.keys.canonical(), "action": self.action});
        if !self.args.is_empty() {
            m["args"] = Value::Object(self.args.clone());
        }
        m
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HotkeyConfig {
    pub enabled: bool,
    pub allow_egress: bool,
    pub bindings: Vec<Binding>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn default_hotkeys() -> Value {
    json!({
        "enabled": true,
        "allow_egress": false,
        "bindings": [
            {"id": "flyout", "keys": "Ctrl+Alt+V", "action": "flyout"},
            {"id": "open-activity", "keys": "Ctrl+Alt+A", "action": "open", "args": {"route": "activity"}},
            {"id": "open-settings", "keys": "Ctrl+Alt+O", "action": "open", "args": {"route": "settings"}},
            {"id": "pause-toggle", "keys": "Ctrl+Alt+P", "action": "pause-toggle"}
        ]
    })
}

fn check_args(action_id: &str, args: &Map<String, Value>) -> Result<(), String> {
    match action_id {
        "open" => match args.get("route").and_then(Value::as_str) {
            Some(r) if ROUTES.contains(&r) && args.len() == 1 => Ok(()),
            _ => Err(format!("action open needs args {{\"route\": one of {}}}", ROUTES.join(", "))),
        },
        "pause" => match args.get("minutes") {
            None if args.is_empty() => Ok(()),
            Some(Value::Number(n)) if args.len() == 1 && n.as_u64().is_some_and(|m| (1..=1440).contains(&m)) => Ok(()),
            _ => Err("action pause takes only args {\"minutes\": 1 to 1440}".into()),
        },
        _ if args.is_empty() => Ok(()),
        _ => Err(format!("action {action_id} takes no args")),
    }
}

/// Check one binding in the given config and return its parsed form or the problem.
fn parse_binding(v: &Value, allow_egress: bool) -> Result<Binding, String> {
    let Some(o) = v.as_object() else { return Err("a binding must be an object".into()) };
    for k in o.keys() {
        if !["id", "keys", "action", "args"].contains(&k.as_str()) {
            return Err(format!("unknown binding setting {k:?}"));
        }
    }
    let id = o.get("id").and_then(Value::as_str).unwrap_or_default();
    if !valid_id(id) {
        return Err("a binding id must be 1 to 32 letters, digits, - or _".into());
    }
    let keys_text = o.get("keys").and_then(Value::as_str).ok_or_else(|| format!("binding {id}: keys must be text such as Ctrl+Alt+A"))?;
    let keys = Accelerator::parse(keys_text).map_err(|e| format!("binding {id}: {e}"))?;
    keys.check_rules().map_err(|e| format!("binding {id}: {e}"))?;
    let action_id = o.get("action").and_then(Value::as_str).unwrap_or_default();
    let Some(def) = action(action_id) else { return Err(format!("binding {id}: unknown action {action_id:?}")) };
    if def.risk == Risk::Egress && !allow_egress {
        return Err(format!("binding {id}: action {action_id} sends data to devices, turn on allow_egress first"));
    }
    let args = match o.get("args") {
        None => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err(format!("binding {id}: args must be an object")),
    };
    check_args(action_id, &args).map_err(|e| format!("binding {id}: {e}"))?;
    Ok(Binding { id: id.to_string(), keys, action: action_id.to_string(), args })
}

/// Parse the whole `hotkeys` setting. The first return is what is usable, the second lists every binding or setting that was refused and why.
pub fn parse_config(value: Option<&Value>) -> (HotkeyConfig, Vec<String>) {
    let default = default_hotkeys();
    let value = value.unwrap_or(&default);
    let mut problems = Vec::new();
    let mut cfg = HotkeyConfig { enabled: true, allow_egress: false, bindings: Vec::new() };
    let Some(o) = value.as_object() else {
        return (HotkeyConfig { enabled: false, ..cfg }, vec!["hotkeys must be an object".into()]);
    };
    for k in o.keys() {
        if !["enabled", "allow_egress", "bindings"].contains(&k.as_str()) {
            problems.push(format!("unknown hotkeys setting {k:?}"));
        }
    }
    for (key, slot) in [("enabled", &mut cfg.enabled), ("allow_egress", &mut cfg.allow_egress)] {
        match o.get(key) {
            None => {}
            Some(Value::Bool(b)) => *slot = *b,
            Some(_) => problems.push(format!("hotkeys.{key} must be true or false")),
        }
    }
    let items: &[Value] = match o.get("bindings") {
        None => &[],
        Some(Value::Array(a)) => a,
        Some(_) => {
            problems.push("hotkeys.bindings must be a list".into());
            &[]
        }
    };
    if items.len() > MAX_BINDINGS {
        problems.push(format!("at most {MAX_BINDINGS} hotkey bindings are allowed, the rest were ignored"));
    }
    let mut ids = HashSet::new();
    let mut keys_seen: HashMap<Accelerator, String> = HashMap::new();
    for item in items.iter().take(MAX_BINDINGS) {
        match parse_binding(item, cfg.allow_egress) {
            Err(e) => problems.push(e),
            Ok(b) => {
                if !ids.insert(b.id.clone()) {
                    problems.push(format!("binding id {} is used twice, the second was ignored", b.id));
                } else if let Some(first) = keys_seen.get(&b.keys) {
                    problems.push(format!("binding {} uses {} which {first} already has, it was ignored", b.id, b.keys.canonical()));
                } else {
                    keys_seen.insert(b.keys, b.id.clone());
                    cfg.bindings.push(b);
                }
            }
        }
    }
    (cfg, problems)
}

/// Problems for the settings validator. Empty means the whole `hotkeys` setting is acceptable as written.
pub fn validate(value: &Value) -> Vec<String> {
    parse_config(Some(value)).1
}

/// The setting as the window shows it: canonical key text and every default filled in.
pub fn to_value(cfg: &HotkeyConfig) -> Value {
    json!({"enabled": cfg.enabled, "allow_egress": cfg.allow_egress, "bindings": cfg.bindings.iter().map(Binding::to_value).collect::<Vec<_>>()})
}

pub fn registry_value() -> Value {
    Value::Array(ACTIONS.iter().map(|a| json!({"id": a.id, "label": a.label, "risk": a.risk.name()})).collect())
}

// ----------------------------------------------------------------------- limiter

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Run,
    Debounced,
    RateLimited,
}

/// Decides whether a key press may run its action. Time is passed in, so tests need no clock.
#[derive(Default)]
pub struct Limiter {
    last: HashMap<String, f64>,
    recent: VecDeque<f64>,
}

impl Limiter {
    pub fn allow(&mut self, binding_id: &str, now: f64) -> Decision {
        if let Some(prev) = self.last.get(binding_id) {
            if now - prev < DEBOUNCE_S {
                return Decision::Debounced;
            }
        }
        while self.recent.front().is_some_and(|t| now - t >= 1.0) {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_PER_SECOND {
            return Decision::RateLimited;
        }
        self.last.insert(binding_id.to_string(), now);
        self.recent.push_back(now);
        Decision::Run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Accelerator {
        Accelerator::parse(s).unwrap()
    }

    #[test]
    fn parsing_forgives_case_spacing_and_aliases() {
        for s in ["ctrl+alt+a", "Ctrl + Alt + A", "CONTROL+ALT+a", "alt+ctrl+A"] {
            assert_eq!(parse(s).canonical(), "Ctrl+Alt+A", "{s}");
        }
        assert_eq!(parse("win+shift+pgup").canonical(), "Shift+Win+PageUp");
        assert_eq!(parse("ctrl+alt+f12").canonical(), "Ctrl+Alt+F12");
        assert_eq!(parse("super+alt+7").canonical(), "Alt+Win+7");
    }

    #[test]
    fn parsing_rejects_nonsense() {
        for s in ["", "+", "ctrl+", "ctrl+alt", "ctrl+alt+ab", "ctrl+ctrl+a", "hyper+a", "ctrl+alt+f25", "ctrl+alt+f0", "ctrl+alt+é", "ctrl+alt+F1x"] {
            assert!(Accelerator::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn modifier_mask_and_virtual_key() {
        let a = parse("ctrl+alt+shift+win+a");
        assert_eq!(a.modifiers(), MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN);
        assert_eq!(a.vk, 0x41);
        assert_eq!(parse("ctrl+alt+f1").vk, 0x70);
        assert_eq!(parse("ctrl+alt+f24").vk, 0x87);
    }

    #[test]
    fn rules_block_typing_keys_and_system_keys() {
        for s in ["a", "ctrl+c", "alt+a", "shift+a", "ctrl+v", "f5"] {
            assert!(parse_or_none(s).is_some_and(|a| a.check_rules().is_err()), "{s} should be refused");
        }
        for s in ["win+l", "win+v", "ctrl+alt+delete", "alt+f4", "win+shift+s", "win+d"] {
            assert!(parse(s).check_rules().is_err(), "{s} should be reserved");
        }
        for s in ["ctrl+alt+a", "ctrl+shift+f", "win+alt+v", "ctrl+f5", "win+q", "alt+shift+1"] {
            assert!(parse(s).check_rules().is_ok(), "{s} should be allowed");
        }
    }

    fn parse_or_none(s: &str) -> Option<Accelerator> {
        Accelerator::parse(s).ok()
    }

    #[test]
    fn defaults_are_valid_and_free_of_egress() {
        let d = default_hotkeys();
        let (cfg, problems) = parse_config(Some(&d));
        assert!(problems.is_empty(), "{problems:?}");
        assert!(cfg.enabled && !cfg.allow_egress);
        assert_eq!(cfg.bindings.len(), 4);
        assert!(cfg.bindings.iter().all(|b| action(&b.action).unwrap().risk != Risk::Egress));
        assert_eq!(parse_config(None).0, cfg);
    }

    #[test]
    fn bad_bindings_are_dropped_one_by_one_and_explained() {
        let v = json!({"bindings": [
            {"id": "ok", "keys": "Ctrl+Alt+A", "action": "flyout"},
            {"id": "bad-key", "keys": "A", "action": "flyout"},
            {"id": "bad-action", "keys": "Ctrl+Alt+B", "action": "run-program", "args": {"cmd": "calc"}},
            {"id": "bad-args", "keys": "Ctrl+Alt+C", "action": "open", "args": {"route": "../../x"}},
            {"id": "extra", "keys": "Ctrl+Alt+D", "action": "flyout", "run": "calc"},
            {"id": "ok", "keys": "Ctrl+Alt+E", "action": "flyout"},
            {"id": "same", "keys": "ctrl+alt+a", "action": "flyout"},
            {"id": "egress", "keys": "Ctrl+Alt+F", "action": "send-clipboard"},
            "not an object"
        ]});
        let (cfg, problems) = parse_config(Some(&v));
        assert_eq!(cfg.bindings.len(), 1);
        assert_eq!(cfg.bindings[0].id, "ok");
        assert_eq!(problems.len(), 8, "{problems:#?}");
        assert!(problems.iter().any(|p| p.contains("unknown action")));
        assert!(problems.iter().any(|p| p.contains("allow_egress")));
    }

    #[test]
    fn egress_needs_the_opt_in() {
        let mut v = json!({"allow_egress": true, "bindings": [{"id": "send", "keys": "Ctrl+Alt+F", "action": "send-clipboard"}]});
        let (cfg, problems) = parse_config(Some(&v));
        assert!(problems.is_empty() && cfg.bindings.len() == 1);
        v["allow_egress"] = json!(false);
        assert_eq!(parse_config(Some(&v)).0.bindings.len(), 0);
    }

    #[test]
    fn a_hand_edited_setting_fails_closed() {
        for v in [json!("x"), json!(5), json!(null), json!([1])] {
            let (cfg, problems) = parse_config(Some(&v));
            assert!(!cfg.enabled && cfg.bindings.is_empty() && !problems.is_empty(), "{v}");
        }
        let (cfg, problems) = parse_config(Some(&json!({"enabled": "yes", "bindings": "no", "color": 1})));
        assert_eq!(problems.len(), 3);
        assert!(cfg.bindings.is_empty());
    }

    #[test]
    fn the_binding_count_is_capped() {
        let many: Vec<Value> = (0..40).map(|i| json!({"id": format!("b{i}"), "keys": format!("Ctrl+Alt+F{}", i % 24 + 1), "action": "flyout"})).collect();
        let (cfg, problems) = parse_config(Some(&json!({"bindings": many})));
        assert!(cfg.bindings.len() <= MAX_BINDINGS);
        assert!(problems.iter().any(|p| p.contains("at most")));
    }

    #[test]
    fn arguments_are_checked_per_action() {
        assert!(check_args("open", &Map::new()).is_err());
        assert!(check_args("open", json!({"route": "logs"}).as_object().unwrap()).is_ok());
        assert!(check_args("pause", &Map::new()).is_ok());
        assert!(check_args("pause", json!({"minutes": 0}).as_object().unwrap()).is_err());
        assert!(check_args("pause", json!({"minutes": 1441}).as_object().unwrap()).is_err());
        assert!(check_args("pause", json!({"minutes": 15}).as_object().unwrap()).is_ok());
        assert!(check_args("flyout", json!({"x": 1}).as_object().unwrap()).is_err());
    }

    #[test]
    fn limiter_debounces_and_caps() {
        let mut l = Limiter::default();
        assert_eq!(l.allow("a", 10.0), Decision::Run);
        assert_eq!(l.allow("a", 10.1), Decision::Debounced);
        assert_eq!(l.allow("a", 10.4), Decision::Run);
        let mut l = Limiter::default();
        let mut runs = 0;
        for i in 0..20 {
            if l.allow(&format!("b{i}"), 50.0 + i as f64 * 0.01) == Decision::Run {
                runs += 1;
            }
        }
        assert_eq!(runs, MAX_PER_SECOND);
        assert_eq!(l.allow("late", 51.5), Decision::Run);
    }

    #[test]
    fn registry_has_no_disruptive_action() {
        for id in ["quit", "restart", "rotate-key", "run", "exec", "shell"] {
            assert!(action(id).is_none(), "{id}");
        }
        assert_eq!(registry_value().as_array().unwrap().len(), ACTIONS.len());
    }
}

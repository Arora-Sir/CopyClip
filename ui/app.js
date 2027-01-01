/* CopyClip window logic. Vanilla JS, no dependencies, no innerHTML: every string reaches the DOM as text. */
"use strict";
(() => {
  // ------------------------------------------------------------------ helpers
  const SVGNS = "http://www.w3.org/2000/svg";
  const $ = (sel, root = document) => root.querySelector(sel);

  function h(tag, attrs, ...kids) {
    const node = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v === null || v === undefined || v === false) continue;
      if (k === "class") node.className = v;
      else if (k === "text") node.textContent = v;
      else if (k.startsWith("on") && typeof v === "function") node.addEventListener(k.slice(2), v);
      else if (v === true) node.setAttribute(k, "");
      else node.setAttribute(k, String(v));
    }
    const add = (kid) => {
      if (kid === null || kid === undefined || kid === false) return;
      if (Array.isArray(kid)) kid.forEach(add);
      else node.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
    };
    kids.forEach(add);
    return node;
  }


  // Append children, skipping null/false and flattening arrays (Element.append would print "null").
  function add(el, ...kids) {
    el.append(...h("div", {}, ...kids).childNodes);
    return el;
  }

  // Replace an element's children. Unlike replaceChildren(), flattens arrays and skips null/false.
  function fill(el, ...kids) {
    const tmp = h("div", {}, ...kids);
    el.replaceChildren(...tmp.childNodes);
    return el;
  }

  function icon(name, cls = "") {
    const svg = document.createElementNS(SVGNS, "svg");
    svg.setAttribute("class", "i " + cls);
    svg.setAttribute("aria-hidden", "true");
    const use = document.createElementNS(SVGNS, "use");
    use.setAttribute("href", "#i-" + name);
    svg.append(use);
    return svg;
  }

  async function api(method, path, body) {
    const opt = { method, credentials: "same-origin", headers: {} };
    if (body !== undefined) {
      opt.headers["Content-Type"] = "application/json";
      opt.body = JSON.stringify(body);
    }
    const r = await fetch(path, opt);
    let data = null;
    try { data = await r.json(); } catch (_) { /* empty body */ }
    if (!r.ok) {
      const err = new Error((data && data.error) || r.statusText || "request failed");
      err.status = r.status;
      err.problems = (data && data.problems) || [];
      throw err;
    }
    return data;
  }

  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  function ago(ts) {
    if (!ts) return "never";
    const s = Math.max(0, Math.floor(Date.now() / 1000 - ts));
    if (s < 5) return "just now";
    if (s < 60) return `${s} s ago`;
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    return `${Math.floor(s / 86400)} d ago`;
  }
  function duration(sec) {
    if (sec < 60) return `${sec} s`;
    if (sec < 3600) return `${Math.floor(sec / 60)} min`;
    if (sec < 86400) return `${Math.floor(sec / 3600)} h ${Math.floor((sec % 3600) / 60)} min`;
    return `${Math.floor(sec / 86400)} d ${Math.floor((sec % 86400) / 3600)} h`;
  }
  function size(n, kind) {
    if (kind === "text" || kind === undefined) return `${n.toLocaleString()} characters`;
    if (n < 1024) return `${n} B`;
    if (n < 1048576) return `${(n / 1024).toFixed(0)} KB`;
    return `${(n / 1048576).toFixed(1)} MB`;
  }
  const clock = (ts) => new Date(ts * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  function dayLabel(ts) {
    const d = new Date(ts * 1000), now = new Date();
    const same = (a, b) => a.toDateString() === b.toDateString();
    const y = new Date(now); y.setDate(now.getDate() - 1);
    return same(d, now) ? "Today" : same(d, y) ? "Yesterday" : d.toLocaleDateString([], { weekday: "long", month: "short", day: "numeric" });
  }

  function toast(message, kind = "ok") {
    const t = h("div", { class: "toast " + kind, role: kind === "er" ? "alert" : "status" },
      icon(kind === "er" ? "alert" : "check"), h("span", { text: message }));
    $("#toasts").append(t);
    setTimeout(() => t.remove(), kind === "er" ? 7000 : 3500);
  }

  function dialog(build) {
    const dlg = h("dialog");
    document.body.append(dlg);
    dlg.addEventListener("close", () => dlg.remove());
    build(dlg);
    dlg.showModal();
    return dlg;
  }

  function confirmBox({ title, body, confirm = "Confirm", danger = false }) {
    return new Promise((resolve) => {
      dialog((dlg) => {
        let result = false;
        dlg.append(
          h("div", { class: "dlg-h" }, h("h1", { text: title })),
          h("div", { class: "dlg-b" }, [].concat(body).map((p) => h("p", { class: "sub", style: "margin:0", text: p }))),
          h("div", { class: "dlg-f" },
            h("button", { class: "btn", text: "Cancel", onclick: () => dlg.close() }),
            h("button", { class: "btn pri" + (danger ? " danger" : ""), text: confirm, onclick: () => { result = true; dlg.close(); } })));
        dlg.addEventListener("close", () => resolve(result));
      });
    });
  }

  let openMenu = null;
  function closeMenu() { if (openMenu) { openMenu.remove(); openMenu = null; } }
  function menu(anchor, items) {
    closeMenu();
    const r = anchor.getBoundingClientRect();
    const m = h("div", { class: "menu", role: "menu", style: `left:${Math.max(8, r.right - 200)}px;top:${r.bottom + 4}px` },
      items.map(([label, fn]) => h("button", { role: "menuitem", text: label, onclick: () => { closeMenu(); fn(); } })));
    document.body.append(m);
    openMenu = m;
    m.querySelector("button").focus();
  }
  document.addEventListener("click", (e) => { if (openMenu && !openMenu.contains(e.target)) closeMenu(); }, true);
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeMenu(); });

  const guard = (fn, ok) => async (...a) => {
    try { const r = await fn(...a); if (ok) toast(typeof ok === "function" ? ok(r) : ok); return r; }
    catch (e) { toast(e.message, "er"); return null; }
  };

  // -------------------------------------------------------------------- state
  const S = {
    status: null, statusKey: "", config: null, events: [], eventsKey: "", actTotal: 0,
    selectedDevice: null, selectedEvent: null, actFilter: "all", actQuery: "", actBefore: null, actBeforeStack: [], actNextBefore: null, actRetention: null,
    logLevel: "ALL", logDevice: "", logQuery: "", logFollow: true, logs: null, logsKey: "",
    restart: new Set(), screen: null, route: "overview", online: true, checks: {}, settingsDirty: () => false,
  };
  const NAV = [["overview", "Overview", "home"], ["devices", "Devices", "phone"], ["activity", "Activity", "pulse"], ["logs", "Logs", "term"]];

  // ------------------------------------------------------------- derived data
  // NOTE: Availability is a device setting on the hub (`availability` in config.json), so it survives a new browser profile and a reinstall.
  // NOTE: Occasional means being offline is normal, so the device is not counted as a problem. Clips for it still wait and send when it returns.
  const isQuiet = (n) => !!(S.status && S.status.nodes && S.status.nodes[n] && S.status.nodes[n].availability === "occasional");
  async function setQuiet(n, on) {
    const info = S.status && S.status.nodes && S.status.nodes[n];
    const label = deviceLabel(n, info);
    try { await api("POST", `/api/devices/${n}/availability`, { availability: on ? "occasional" : "always" }); } catch (e) { toast(e.message, "er"); return; }
    toast(on ? `${label} is now Occasional. It is not counted as a problem while offline.` : `${label} is now Always online. You will be told when it is offline.`);
    S.statusKey = ""; await pollStatus(true);
  }
  // Marks saved by an older version lived in this browser profile. Move them to the hub once, then forget them.
  async function migrateQuiet() {
    if (S.quietMigrated || !S.status) return;
    S.quietMigrated = true;
    let old = [];
    try { old = JSON.parse(localStorage.getItem("cc_quiet") || "[]"); } catch (_) { /* storage blocked */ }
    if (!Array.isArray(old) || !old.length) return;
    try {
      for (const n of old) if (S.status.nodes[n] && !isQuiet(n)) await api("POST", `/api/devices/${n}/availability`, { availability: "occasional" });
      localStorage.removeItem("cc_quiet");
      S.statusKey = ""; await pollStatus(true);
    } catch (_) { S.quietMigrated = false; /* an older hub has no such route, keep the local marks and try next time */ }
  }
  const waitingNames = () => ((S.status && S.status.outbox_targets) || []).filter((n) => {
    const i = S.status.nodes[n]; return !isQuiet(n) && i && !i.paused && i.enabled !== false;
  });
  const waitingCount = () => waitingNames().length;
  // Relative times are refreshed in place so the layout never re-mounts or jumps.
  setInterval(() => document.querySelectorAll("[data-ago]").forEach((el) => {
    const ts = Number(el.getAttribute("data-ago")); if (!ts) return;
    const t = ago(ts); el.textContent = el.hasAttribute("data-strip") ? t.replace(" ago", "") : t;
  }), 5000);
  const deviceNodes = () => Object.entries((S.status && S.status.nodes) || {}).filter(([n]) => n !== "laptop");
  function deviceState(info) {
    if (!info) return { tone: "mu", text: "Disabled" };
    if (info.paused) return { tone: "mu", text: "Paused" };
    if (info.available) return { tone: "ok", text: info.locked ? "Connected, screen locked" : "Connected" };
    return { tone: "er", text: "Offline" };
  }
  function summary() {
    const st = S.status;
    // Devices the person switched off, or marked as occasional while offline, are not a problem.
    const quiet = deviceNodes().filter(([n, i]) => isQuiet(n) && !i.available && !i.paused);
    const nodes = deviceNodes().filter(([n, i]) => !i.paused && i.enabled !== false && !(isQuiet(n) && !i.available));
    const online = nodes.filter(([, i]) => i.available && !i.paused).length;
    const total = nodes.length;
    if (st.paused) {
      const until = st.paused_until ? ` until ${clock(st.paused_until)}` : "";
      return { tone: "mu", icon: "pause", title: "Sync is paused", sub: `Nothing is being copied${until}. Resume to continue.`, label: "Paused", online, total };
    }
    if (total === 0) return { tone: "mu", icon: "info", title: "No devices yet", sub: "Add a phone or tablet to start sharing your clipboard.", label: "No devices", online, total };
    if (online === total) return { tone: "ok", icon: "check", title: "All devices connected", sub: `Clipboard is in sync across this PC and ${plural(total, "device", "devices")}.${quiet.length ? ` ${quiet.map(([n, i]) => deviceLabel(n, i)).join(", ")} is occasional and offline, so it is not counted.` : ""}`, label: "All online", online, total };
    if (online > 0) return { tone: "wn", icon: "alert", title: `${online} of ${total} devices connected`, sub: "Clips for offline devices wait safely and send when they return.", label: "Degraded", online, total };
    return { tone: "er", icon: "alert", title: "No devices connected", sub: "CopyClip keeps retrying in the background.", label: "Offline", online, total };
  }
  function deviceIcon(name, info) {
    const s = `${name} ${(info && info.label) || ""}`.toLowerCase();
    return s.includes("tab") ? "tablet" : s.includes("laptop") || s.includes("pc") ? "laptop" : "phone";
  }
  const deviceLabel = (name, info) => (info && info.label && info.label !== name ? info.label : name);

  // ------------------------------------------------------------------- shared
  function pill(tone, text) { return h("span", { class: "pl " + tone, text }); }
  function pageHeader(title, subtitle, ...actions) {
    return h("div", { class: "hd" }, h("div", {}, h("h1", { text: title }), subtitle && h("div", { class: "sub", text: subtitle })),
      actions.length ? h("div", { class: "row" }, actions) : null);
  }
  function switchBtn(on, label, onToggle, disabled = false) {
    const b = h("button", { class: "sw", role: "switch", "aria-checked": String(!!on), "aria-label": label, disabled });
    b.addEventListener("click", () => { const next = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(next)); onToggle(next); });
    return b;
  }
  function restartBanner() {
    if (!S.restart.size) return null;
    return h("div", { class: "banner", role: "status" }, icon("refresh"),
      h("div", { class: "grow", text: `Restart CopyClip to apply: ${[...S.restart].join(", ")}.` }),
      h("button", { class: "btn pri", text: "Restart now", onclick: doRestart }));
  }
  async function doRestart() {
    if (!await confirmBox({ title: "Restart CopyClip?", body: "Syncing pauses for a few seconds. A new window opens when it is back.", confirm: "Restart" })) return;
    try { await api("POST", "/api/restart", {}); } catch (e) { return toast(e.message, "er"); }
    showRestarting();
  }
  function showRestarting() {
    fill(document.body, h("p", { style: "padding:32px", text: "CopyClip is restarting. A new window will open in a moment. You can close this one." }));
    setTimeout(() => window.close(), 1500);
  }

  function pauseMenu(anchor) {
    const st = S.status;
    if (st.paused) return post("/api/pause", { paused: false }, "Sync resumed");
    menu(anchor, [
      ["Pause for 15 minutes", () => post("/api/pause", { paused: true, minutes: 15 }, "Paused for 15 minutes")],
      ["Pause for 1 hour", () => post("/api/pause", { paused: true, minutes: 60 }, "Paused for 1 hour")],
      ["Pause until I resume", () => post("/api/pause", { paused: true }, "Sync paused")],
    ]);
  }
  async function post(path, body, okMsg) {
    const r = await guard(() => api("POST", path, body || {}), okMsg)();
    await pollStatus(true);
    return r;
  }
  const openFolder = (which) => guard(() => api("POST", "/api/folders/open", { which }))();
  const sendClipboard = guard(() => api("POST", "/api/send-clipboard", {}), (r) => `Sent ${r.sent.toLocaleString()} characters to your devices`);

  // Two plain choices that name the state, with the effect in words. The old single button named the action, which read like the opposite of the state.
  function availabilityControl(name) {
    const quiet = isQuiet(name);
    const choice = (v, label, tip) => h("button", { role: "radio", "aria-checked": String(quiet === (v === "occasional")), "aria-label": label, title: tip, text: label,
      onclick: () => { if (quiet !== (v === "occasional")) setQuiet(name, v === "occasional"); } });
    return h("div", { class: "avail" },
      h("div", { class: "seg", role: "radiogroup", "aria-label": "Availability" },
        choice("always", "Always online", "CopyClip reports this device as a problem when it is offline."),
        choice("occasional", "Occasional", "Being offline is normal for this device, so it is not counted as a problem. Clips for it still wait and send when it returns.")),
      h("div", { class: "hint", text: quiet ? "Offline is normal for this device, so it is not counted as a problem." : "CopyClip tells you when this device is offline." }));
  }

  // One button per folder that is really different. Sources that share a folder are listed in its tooltip. See copyclip_core::folders.
  function folderButtons(nodes) {
    const list = S.folders || [];
    const label = (src) => src === "screenshots" ? "Screenshots" : src === "camera" ? "Camera photos" : (() => { const n = src.slice(7); const hit = nodes.find(([k]) => k === n); return hit ? deviceLabel(n, hit[1]) : n; })();
    return list.map((f) => {
      const first = f.sources[0];
      const shared = f.sources.slice(1).map(label);
      const tip = `${f.path}${f.exists ? "" : " (created when you open it)"}${shared.length ? `. Also used by ${shared.join(", ")}.` : ""}`;
      return h("button", { class: "btn", title: tip, "aria-label": `Open the ${label(first)} folder`, onclick: () => openFolder(first) }, icon(first === "camera" ? "camera" : "folder"), label(first));
    });
  }
  async function loadFolders() {
    try { const r = await api("GET", "/api/folders"); const key = JSON.stringify(r.folders); if (key !== S.foldersKey) { S.foldersKey = key; S.folders = r.folders; return true; } } catch (_) { /* an older hub has no folders route, the fixed buttons stay */ }
    return false;
  }

  function deviceRow(name, info, { compact = false } = {}) {
    const st = deviceState(info);
    return h("div", { class: compact ? "dv" : "card dv" },
      h("div", { class: "tile" }, icon(deviceIcon(name, info))),
      h("div", { class: "dm" },
        h("div", { class: "dn" }, deviceLabel(name, info), pill(st.tone, st.text), isQuiet(name) && pill("mu", "Occasional")),
        h("div", { class: "ds", text: [name !== deviceLabel(name, info) ? name : null, (info.transport || "adb").toUpperCase(), info.address].filter(Boolean).join(" · ") })),
      h("div", { class: "row" },
        !compact && h("button", { class: "btn sub ib", "aria-label": `Reconnect ${deviceLabel(name, info)}`, title: "Reconnect",
          onclick: () => post(`/api/devices/${name}/reconnect`, {}, `Reconnecting ${deviceLabel(name, info)}`) }, icon("refresh")),
        switchBtn(!info.paused, `Sync with ${deviceLabel(name, info)}`, (on) => post(`/api/devices/${name}/${on ? "resume" : "pause"}`, {}))));
  }

  const copyClip = (e) => guard(() => api("POST", `/api/activity/${e.id}/copy`, {}), e.has_image ? "Image copied. Paste it anywhere." : "Text copied. Paste it anywhere.")();
  const copyImage = copyClip;
  function imageStrip(limit = 8) {
    const imgs = S.events.filter((e) => e.has_image).slice(0, limit);
    if (!imgs.length) return null;
    return h("div", { class: "strip", role: "list", "aria-label": "Recent pictures. Select one to copy the full image." },
      imgs.map((e) => h("button", { class: "th", role: "listitem", title: `${e.origin === "laptop" ? "This PC" : e.origin}, ${ago(e.ts)}. Copy the full image.`,
        "aria-label": `Copy the full image from ${e.origin === "laptop" ? "this PC" : e.origin}, ${ago(e.ts)}`, onclick: () => copyImage(e) },
        h("img", { src: `/api/activity/${e.id}/image`, alt: "", loading: "lazy", decoding: "async" }), h("span", { text: "Copy" }))));
  }

  // The first words of a text clip, so a row can be recognised without opening it. Sensitive clips and clips with previews off have none.
  function snippet(e) {
    if (e.sensitive || e.kind !== "text" || typeof e.preview !== "string" || !e.preview.trim()) return null;
    const flat = e.preview.replace(/[\u0000-\u001f\u007f]+/g, " ").replace(/\s+/g, " ").trim();
    return h("div", { class: "pv", title: flat.slice(0, 500), text: flat.length > 90 ? `${flat.slice(0, 90)}…` : flat });
  }
  function activityRow(e, { onclick, selected } = {}) {
    const kindIcon = e.sensitive ? "lock" : e.kind === "image" ? "image" : e.kind === "camera" ? "camera" : "text";
    const shown = e.targets.filter((t) => t.status !== "paused" && t.status !== "superseded" && !(e.status === "delivered" && t.status === "queued"));
    const targets = shown.map((t) => (t.status === "mirrored" ? `${t.node} (sync)` : t.node)).join(", ")
      || e.targets.map((t) => t.node).join(", ");
    const waitingOn = e.status === "delivered" ? e.targets.filter((t) => t.status === "queued").map((t) => t.node) : [];
    const route = e.targets.length ? `${e.origin === "laptop" ? "This PC" : e.origin} to ${targets}${waitingOn.length ? `. ${waitingOn.join(", ")} waiting` : ""}` : e.origin === "laptop" ? "This PC" : e.origin;
    const tone = { delivered: "ok", queued: "wn", skipped: "wn", paused: "mu", partial: "wn", superseded: "mu", insync: "mu" }[e.status] || "mu";
    const label = { delivered: "Delivered", queued: "Queued", skipped: "Skipped", paused: "Paused", partial: "Partial", insync: "In sync" }[e.status] || e.status;
    const body = [
      e.has_image
        ? h("img", { class: "rt", src: `/api/activity/${e.id}/image`, alt: "", loading: "lazy", decoding: "async" })
        : h("div", { class: "at" }, icon(kindIcon, "sm")),
      h("div", { class: "ab" },
        h("b", { text: e.sensitive ? "Sensitive clip" : e.kind === "image" ? `Image, ${size(e.size, "bytes")}` : e.kind === "camera" ? `Camera photo, ${size(e.size, "bytes")}` : `Text, ${size(e.size)}` }),
        snippet(e),
        h("div", { class: "l2", text: [route, e.reason].filter(Boolean).join(" · ") })),
    ];
    if (onclick) body.push(pill(tone, label));
    body.push(h("span", { class: "when", "data-ago": String(e.ts), text: ago(e.ts) }));
    // One stripe: the copy button lives inside the row, so hover and selection cover it too. Overview and the flyout get it as well, so any list can copy.
    const what = e.has_image ? (e.kind === "camera" ? "camera photo" : "image") : "text";
    body.push((e.has_image || e.has_text) && !e.sensitive
      ? h("button", { class: "cp", title: e.has_image ? "Copy the full image" : "Copy the text", "aria-label": `Copy ${what}, ${size(e.size, e.has_image ? "bytes" : undefined)}, ${ago(e.ts)}`,
          onclick: (ev) => { ev.stopPropagation(); copyClip(e); } }, icon("copy"))
      : h("span", { class: "cp ph0", "aria-hidden": "true", title: e.sensitive ? "Sensitive clips are never shown or copied from the history" : "" }));
    if (!onclick) return h("div", { class: "ar" }, body);
    return h("div", { class: "ar click" + (selected ? " sel" : ""), role: "button", tabindex: "0", "aria-pressed": String(!!selected), onclick,
      onkeydown: (ev) => { if ((ev.key === "Enter" || ev.key === " ") && ev.target === ev.currentTarget) { ev.preventDefault(); onclick(); } } }, body);
  }

  // ----------------------------------------------------------------- overview
  function overviewScreen() {
    const st = S.status;
    const page = h("div", { class: "page" });
    if (!st) { add(page, h("div", { class: "skeleton" }), h("div", { class: "skeleton" })); return page; }
    const sm = summary();
    const nodes = deviceNodes();
    const offline = nodes.filter(([n, i]) => !i.available && !i.paused && i.enabled !== false && !isQuiet(n));
    const waiting = waitingNames();
    const lastClip = Math.max(0, ...Object.values(st.nodes).map((n) => n.last_clip_ts || 0));

    add(page, restartBanner(),
      pageHeader("Overview", "Your clipboard, shared across this PC and your devices.",
        h("button", { class: "btn", onclick: (e) => pauseMenu(e.currentTarget) }, icon(st.paused ? "play" : "pause"), st.paused ? "Resume sync" : "Pause sync"),
        h("button", { class: "btn pri", onclick: () => post("/api/devices/all/reconnect", {}, "Reconnecting devices") }, icon("refresh"), "Reconnect devices")));

    if (offline.length && !st.paused) {
      const [name, info] = offline[0];
      add(page, h("div", { class: "banner", role: "status" }, icon("alert"),
        h("div", { class: "grow" }, h("b", { text: `${deviceLabel(name, info)} is unreachable. ` }),
          info.last_error ? `${info.last_error.replace(/\.$/, "")}.` : "Wireless ADB may need re-arming after a restart.",
          waiting.length ? ` ${plural(waiting.length, "clip is", "clips are")} waiting and will send when it reconnects.` : ""),
        h("button", { class: "btn", text: "Treat as occasional", title: "Occasional devices are expected to be offline sometimes. This one stops counting as a problem while offline, and clips for it still wait and send when it returns.", onclick: () => setQuiet(name, true) }),
        h("button", { class: "btn", text: "Details", onclick: () => { S.selectedDevice = name; location.hash = "#/devices"; } }),
        h("button", { class: "btn pri", text: "Retry now", onclick: () => post(`/api/devices/${name}/reconnect`, {}, `Retrying ${deviceLabel(name, info)}`) })));
    }

    const hero = h("section", { class: "card hero", "aria-label": "Status" },
      h("div", { class: "hr" }, h("div", { class: "ht " + sm.tone }, icon(sm.icon)),
        h("div", {}, h("div", { class: "hh", text: sm.title }), h("div", { class: "sub", text: sm.sub }))),
      h("div", { class: "ms" },
        h("div", { class: "m" }, h("b", { text: String(st.stats.delivered) }), h("span", { text: "Delivered", title: "Clips delivered since CopyClip started" })),
        h("div", { class: "m" }, h("b", { text: String(waiting.length) }), h("span", { text: "Waiting", title: waiting.length ? `Queued for ${waiting.join(", ")}` : "Nothing is waiting for a device" })),
        h("div", { class: "m" }, h("b", { text: String(st.stats.skipped) }), h("span", { text: "Skipped", title: "Clips blocked by your size, type or sensitivity settings" })),
        h("div", { class: "m" }, h("b", { "data-ago": lastClip ? String(lastClip) : "", "data-strip": "1", text: lastClip ? ago(lastClip).replace(" ago", "") : "none" }), h("span", { text: "Last clip" }))));

    const devicesCard = h("section", { class: "card pn", "aria-label": "Devices" },
      h("div", { class: "ph" }, h("h2", { text: "Devices" }), h("button", { class: "btn sub", text: "Manage devices", onclick: () => { location.hash = "#/devices"; } })),
      h("div", { class: "pb" },
        nodes.length ? nodes.map(([n, i]) => deviceRow(n, i, { compact: true })) : h("div", { class: "empty" }, "No devices configured.",
          h("div", {}, h("button", { class: "btn pri", style: "margin-top:12px", text: "Add a device", onclick: () => { location.hash = "#/devices"; setTimeout(() => editDeviceDialog(null), 50); } }))),
        (st.domains || []).map((d) => h("div", { class: "dv" },
          h("div", { class: "tile" }, icon("pulse")),
          h("div", { class: "dm" }, h("div", { class: "dn" }, `${d.domain} sync group`, pill(d.healthy ? "ok" : "wn", d.healthy ? "Healthy" : "Degraded")),
            h("div", { class: "ds", text: d.screenshot_warning ? `Samsung Continuity mirroring. Representative: ${d.representative || "none"}. ${d.screenshot_warning}` : `Samsung Continuity mirroring. Representative: ${d.representative || "none"}` }))))));

    const activityCard = h("section", { class: "card pn", "aria-label": "Recent activity" },
      h("div", { class: "ph" }, h("h2", { text: "Recent activity" }), h("button", { class: "btn sub", text: "View all", onclick: () => { location.hash = "#/activity"; } })),
      h("div", { class: "pb" }, S.events.length ? S.events.slice(0, 4).map((e) => activityRow(e)) : h("div", { class: "empty", text: "Nothing copied yet." })));

    const actions = h("section", { class: "card qs", "aria-label": "Quick actions" },
      h("h2", { text: "Quick actions" }),
      h("div", { class: "chips" },
        h("button", { class: "btn pri", onclick: sendClipboard }, icon("send"), "Send clipboard to all devices"),
        S.folders
          ? folderButtons(nodes)
          : [h("button", { class: "btn", onclick: () => openFolder("screenshots") }, icon("folder"), "Screenshots"),
            h("button", { class: "btn", onclick: () => openFolder("camera") }, icon("camera"), "Camera photos"),
            nodes.map(([n, i]) => h("button", { class: "btn", onclick: () => openFolder("device:" + n) }, icon("folder"), deviceLabel(n, i)))]));
    add(page, hero, h("div", { class: "cols" }, devicesCard, activityCard), actions);
    loadFolders().then((changed) => { if (changed && S.route === "overview") refreshScreen(); });
    return page;
  }

  // ------------------------------------------------------------------ devices
  function configDevices() {
    return (S.config && S.config.config.devices) || [];
  }
  function groupOf(name) {
    const d = ((S.config && S.config.config.domains) || []).find((x) => x.members.includes(name));
    return d ? d.name : "";
  }

  function devicesScreen() {
    const page = h("div", { class: "page" });
    if (!S.status || !S.config) { add(page, h("div", { class: "skeleton" })); return page; }
    const list = configDevices();
    if (!S.selectedDevice || !list.some((d) => d.name === S.selectedDevice)) S.selectedDevice = list[0] ? list[0].name : null;
    add(page, restartBanner(),
      pageHeader("Devices", "Add, test and manage the devices that share this PC's clipboard.",
        h("button", { class: "btn pri", onclick: () => editDeviceDialog(null) }, icon("plus"), "Add device")));
    if (!list.length) {
      add(page, h("div", { class: "card empty" }, "No devices yet. Turn on wireless debugging on your phone, then add it here."));
      return page;
    }
    const left = h("div", { class: "lst", role: "list" }, list.map((d) => {
      const info = S.status.nodes[d.name];
      const stt = d.enabled === false ? { tone: "mu", text: "Disabled" } : deviceState(info);
      return h("button", { class: "it", role: "listitem", "aria-current": String(d.name === S.selectedDevice),
        onclick: () => { S.selectedDevice = d.name; refreshScreen(); } },
        h("div", { class: "tile" }, icon(deviceIcon(d.name, d))),
        h("div", { class: "im" }, h("b", { text: deviceLabel(d.name, d) }), h("span", { text: `${d.name} · ${groupOf(d.name) || "standalone"}` })),
        pill(stt.tone, stt.text));
    }));
    add(page, h("div", { class: "split" }, left, deviceDetail(list.find((d) => d.name === S.selectedDevice))));
    return page;
  }

  function deviceDetail(dev) {
    const info = S.status.nodes[dev.name];
    const stt = dev.enabled === false ? { tone: "mu", text: "Disabled" } : deviceState(info);
    const checks = h("div", { id: "checks" });
    const showChecks = (r) => fill(checks, r.steps.map((s) => h("div", { class: "ck " + (s.ok ? "ok" : "er") }, icon(s.ok ? "check" : "alert"),
      h("span", { text: `${s.step}: ${s.detail}` }), h("span", { class: "ms2", text: `${s.ms} ms` }))));
    if (S.checks[dev.name]) showChecks(S.checks[dev.name]);
    const runChecks = async () => {
      fill(checks, h("div", { class: "ck" }, "Running checks..."));
      const r = await guard(() => api("POST", "/api/devices/test", { address: dev.device, transport: dev.transport || "adb" }))();
      if (!r) return fill(checks);
      S.checks[dev.name] = r;
      showChecks(r);
    };
    return h("div", { class: "det" },
      h("section", { class: "card dh" },
        h("div", { class: "tile" }, icon(deviceIcon(dev.name, dev), "")),
        h("div", { style: "flex:1;min-width:160px" }, h("div", { class: "hh", text: deviceLabel(dev.name, dev) }),
          h("div", { class: "sub" }, pill(stt.tone, stt.text), info ? [" last clip ", h("span", { "data-ago": info.last_clip_ts ? String(info.last_clip_ts) : "", text: ago(info.last_clip_ts) })] : "")),
        info && h("button", { class: "btn", onclick: () => post(`/api/devices/${dev.name}/reconnect`, {}, "Reconnecting") }, icon("refresh"), "Reconnect"),
        availabilityControl(dev.name),
        info && switchBtn(!info.paused, `Sync with ${deviceLabel(dev.name, dev)}`, (on) => post(`/api/devices/${dev.name}/${on ? "resume" : "pause"}`, {}))),
      h("section", { class: "card", "aria-label": "Connection details" }, h("div", { class: "kv" },
        h("div", { text: "Name" }), h("div", { class: "mono", text: dev.name }),
        h("div", { text: "Address" }), h("div", { class: "mono", text: dev.device }),
        h("div", { text: "Transport" }), h("div", { text: (dev.transport || "adb") === "adb" ? "ADB over Tailscale (no app on the device)" : "TCP with shared key" }),
        h("div", { text: "Sync group" }), h("div", { text: groupOf(dev.name) ? `${groupOf(dev.name)} (mirrors by itself)` : "Standalone" }),
        info && h("div", { text: "Screen" }), info && h("div", { text: info.locked ? "Locked, clips are held until unlock" : "Unlocked" }),
        info && info.last_error && h("div", { text: "Last error" }), info && info.last_error && h("div", { text: info.last_error }))),
      h("section", { class: "card", "aria-label": "Health checks" },
        h("div", { class: "row", style: "justify-content:space-between;padding:14px 20px 8px" }, h("h2", { text: "Health checks" }),
          h("button", { class: "btn sub", text: "Run checks", onclick: runChecks })), checks),
      h("div", { class: "row" },
        h("button", { class: "btn", onclick: () => editDeviceDialog(dev) }, icon("edit"), "Edit"),
        h("button", { class: "btn sub danger", onclick: () => removeDevice(dev) }, icon("trash"), "Remove")));
  }

  async function removeDevice(dev) {
    if (!await confirmBox({ title: `Remove ${deviceLabel(dev.name, dev)}?`, body: "It stops syncing after the next restart. You can add it again any time.", confirm: "Remove", danger: true })) return;
    const r = await guard(() => api("DELETE", `/api/devices/${dev.name}`))();
    if (r) { r.restart_required.forEach((k) => S.restart.add(k)); await loadConfig(); refreshScreen(); toast("Device removed"); }
  }

  function editDeviceDialog(existing) {
    const groups = [...new Set(((S.config && S.config.config.domains) || []).map((d) => d.name))];
    dialog((dlg) => {
      const f = {
        name: h("input", { class: "in", value: existing ? existing.name : "", "aria-label": "Name", maxlength: "32", autocomplete: "off" }),
        label: h("input", { class: "in", value: (existing && existing.label) || "", "aria-label": "Display name", maxlength: "60", placeholder: "Optional, for example Work phone" }),
        addr: h("input", { class: "in mono", value: existing ? existing.device : "", "aria-label": "Address", placeholder: "100.x.x.x:5555", autocomplete: "off" }),
        transport: h("select", { class: "in", "aria-label": "Connection" }, h("option", { value: "adb", text: "ADB over Tailscale (recommended)" }), h("option", { value: "tcp", text: "TCP with shared key" })),
        group: h("select", { class: "in", "aria-label": "Sync group" }, h("option", { value: "none", text: "None, standalone device" }),
          groups.map((g) => h("option", { value: g, text: `${g} (devices that already mirror each other)` })), h("option", { value: "__new", text: "New group..." })),
        newGroup: h("input", { class: "in", placeholder: "Group name", "aria-label": "New group name", hidden: true, maxlength: "32" }),
      };
      f.transport.value = (existing && existing.transport) || "adb";
      f.group.value = existing ? groupOf(existing.name) || "none" : "none";
      let enabled = existing ? existing.enabled !== false : true;
      const errBox = h("div", { class: "err", role: "alert", hidden: true });
      const tests = h("div", { class: "tst", role: "status", "aria-label": "Connection test", hidden: true });
      f.group.addEventListener("change", () => { f.newGroup.hidden = f.group.value !== "__new"; });
      const test = async () => {
        tests.hidden = false; fill(tests, h("div", { class: "tr" }, "Testing..."));
        try {
          const r = await api("POST", "/api/devices/test", { address: f.addr.value, transport: f.transport.value });
          fill(tests, r.steps.map((s) => h("div", { class: "tr " + (s.ok ? "ok" : "er") }, icon(s.ok ? "check" : "alert"), h("span", { text: `${s.step}: ${s.detail}` }), h("span", { class: "ms2", text: `${s.ms} ms` }))));
        } catch (e) { fill(tests, h("div", { class: "tr er" }, icon("alert"), e.message)); }
      };
      const save = async () => {
        errBox.hidden = true;
        const grp = f.group.value === "__new" ? f.newGroup.value.trim() : f.group.value;
        const device = { name: f.name.value.trim(), device: f.addr.value.trim(), transport: f.transport.value, enabled, label: f.label.value.trim() };
        try {
          const r = existing ? await api("PUT", `/api/devices/${existing.name}`, { device, group: grp }) : await api("POST", "/api/devices", { device, group: grp });
          r.restart_required.forEach((k) => S.restart.add(k));
          S.selectedDevice = device.name;
          dlg.close(); await loadConfig(); refreshScreen();
          toast(existing ? "Device saved" : "Device added. Restart CopyClip to start syncing with it.");
        } catch (e) {
          errBox.hidden = false; fill(errBox, icon("alert", "sm"), (e.problems.length ? e.problems : [e.message]).join(". "));
        }
      };
      dlg.append(
        h("div", { class: "dlg-h" }, h("h1", { text: existing ? "Edit device" : "Add a device" }), h("div", { class: "hint", text: "Wireless debugging must be on. No app is installed on the device." })),
        h("div", { class: "dlg-b" },
          h("label", { class: "f" }, "Name", f.name, h("span", { class: "hint", text: "Short id used in logs and settings. Letters, digits, - and _." })),
          h("label", { class: "f" }, "Display name", f.label),
          h("label", { class: "f" }, "Address", f.addr, h("span", { class: "hint", text: "Tailscale IP and port, for example 100.x.x.x:5555." })),
          h("label", { class: "f" }, "Connection", f.transport),
          h("label", { class: "f" }, "Sync group", f.group, f.newGroup),
          h("div", { class: "row", style: "justify-content:space-between" },
            h("div", {}, h("b", { style: "font-weight:500;font-size:13px", text: "Enabled" }), h("div", { class: "hint", text: "Disabled devices stay saved but are not contacted." })),
            switchBtn(enabled, "Enabled", (v) => { enabled = v; })),
          tests, errBox),
        h("div", { class: "dlg-f" },
          h("button", { class: "btn", style: "margin-right:auto", text: "Test connection", onclick: test }),
          h("button", { class: "btn", text: "Cancel", onclick: () => dlg.close() }),
          h("button", { class: "btn pri", text: existing ? "Save" : "Add device", onclick: save })));
      f.name.focus();
    });
  }

  // ----------------------------------------------------------------- activity
  const ACT_FILTERS = [["all", "All"], ["text", "Text"], ["image", "Images"], ["camera", "Camera"], ["sensitive", "Sensitive"], ["skipped", "Skipped"]];
  function activityScreen() {
    const page = h("div", { class: "page fill" });
    const feed = h("section", { class: "card list", "aria-label": "Clip history" });
    const detail = h("aside", { class: "card", style: "width:320px;flex:none;padding:20px;display:flex;flex-direction:column;gap:14px", "aria-label": "Clip details" });
    const retBanner = h("div", { class: "banner", role: "alert", hidden: true });
    const subtitle = h("p", { class: "sub", text: "Every clip that moved, where it went, and why anything was skipped." });
    const loadRetBanner = () => api("GET", "/api/activity/retention").then((r) => {
      S.actRetention = r;
      if (r && r.problem) { retBanner.hidden = false; fill(retBanner, icon("alert"), h("div", { class: "grow", text: r.problem })); }
      else retBanner.hidden = true;
    }).catch(() => {});
    loadRetBanner();
    const historyPage = (before, { push = false, pop = false, reset = false } = {}) => {
      if (reset) S.actBeforeStack = [];
      else if (push) S.actBeforeStack.push(S.actBefore);
      else if (pop) before = S.actBeforeStack.length ? S.actBeforeStack.pop() : null;
      S.actBefore = before;
      S.selectedEvent = null;
      feed.scrollTop = 0;
      pollActivity(true);
    };
    const newest = h("button", { class: "btn", text: "Newest clips", onclick: () => historyPage(null, { reset: true }) });
    const newer = h("button", { class: "btn", text: "Newer page", onclick: () => historyPage(null, { pop: true }) });
    const older = h("button", { class: "btn", text: "Earlier clips", onclick: () => historyPage(S.actNextBefore, { push: true }) });
    const pagination = h("div", { class: "row", "aria-label": "Activity pages" }, newest, newer, older);
    let detailKey;
    let previewKey;
    let preview;
    const render = () => {
      subtitle.textContent = S.actTotal ? `Every clip that moved, where it went, and why anything was skipped. ${plural(S.actTotal, "clip", "clips")} available.` : "Every clip that moved, where it went, and why anything was skipped.";
      newest.hidden = S.actBefore === null;
      newer.hidden = S.actBeforeStack.length === 0 || (S.actBeforeStack.length === 1 && S.actBeforeStack[0] === null);
      older.hidden = S.actNextBefore === null;
      pagination.hidden = newest.hidden && newer.hidden && older.hidden;
      const evs = S.events;
      const keepScroll = feed.scrollTop;
      fill(feed, );
      if (!evs.length) add(feed, h("div", { class: "empty", text: S.actFilter === "all" && !S.actQuery ? (S.actRetention && S.actRetention.problem ? "Saved history is currently hidden. New clips appear in this session." : "Nothing copied yet. Copy something on any device.") : "No clips match this filter." }));
      let lastDay = "";
      evs.forEach((e) => {
        const d = dayLabel(e.ts);
        if (d !== lastDay) { add(feed, h("div", { class: "day", text: d })); lastDay = d; }
        add(feed, activityRow(e, { selected: e.id === S.selectedEvent, onclick: () => { S.selectedEvent = e.id; render(); } }));
      });
      feed.scrollTop = keepScroll;
      const sel = evs.find((e) => e.id === S.selectedEvent) || evs[0];
      const nextDetailKey = JSON.stringify(sel ?? null);
      if (nextDetailKey === detailKey) return;
      detailKey = nextDetailKey;
      const nextPreviewKey = sel && !sel.has_image ? JSON.stringify([sel.id, sel.preview, sel.has_text, sel.sensitive, sel.image_state]) : null;
      const keepPreview = nextPreviewKey === previewKey && preview;
      const previewScroll = keepPreview ? preview.scrollTop : 0;
      const previewFocused = keepPreview && document.activeElement === preview;
      if (!keepPreview) {
        previewKey = nextPreviewKey;
        const missingText = sel && (sel.image_state === "missing"
          ? "Original image file was moved or deleted."
          : sel.image_state === "unsupported"
            ? "Preview unavailable for this image format. The original file stays in your backup folder."
            : sel.kind === "image" || sel.kind === "camera"
              ? "Image unavailable."
              : "No preview for this type.");
        preview = nextPreviewKey && h("div", { class: "card clip-preview",
          role: "region", "aria-label": "Clip text preview", tabindex: sel.preview !== null ? "0" : null,
          text: sel.preview ?? (sel.sensitive ? "Hidden. Sensitive clips never show a preview." : missingText) });
        if (preview && sel.has_text) {
          const box = preview;
          api("GET", `/api/activity/${sel.id}/text`).then(({ text }) => {
            box.textContent = text;
          }).catch(() => {
            box.textContent = "Full clip text is unavailable.";
          });
        }
      }
      fill(detail, );
      if (!sel) { add(detail, h("div", { class: "empty", text: "Select a clip to see its details." })); return; }
      const copyPicture = sel.has_image && h("button", { class: "btn pri", onclick: () => copyImage(sel) }, icon("copy"), "Copy full image");
      const picture = sel.has_image && h("img", {
        src: `/api/activity/${sel.id}/image`, alt: "Picture from this clip", decoding: "async",
        onerror: (event) => {
          copyPicture.disabled = true;
          event.currentTarget.replaceWith(h("div", { class: "card clip-preview", text: "Original image file was moved or deleted." }));
        },
      });
      add(detail, 
        h("div", { class: "row", style: "justify-content:space-between" }, h("h2", { text: sel.sensitive ? "Sensitive clip" : `${sel.kind[0].toUpperCase()}${sel.kind.slice(1)} clip` }), pill({ delivered: "ok" }[sel.status] || "wn", sel.status)),
        sel.has_image
          ? h("div", { class: "imgbox" }, picture, copyPicture)
          : h("div", { class: "imgbox" }, preview,
              sel.has_text ? h("button", { class: "btn pri", onclick: () => copyClip(sel) }, icon("copy"), "Copy text") : null),
        h("div", { class: "kv", style: "grid-template-columns:116px 1fr" },
          h("div", { text: "From" }), h("div", { text: sel.origin === "laptop" ? "This PC" : sel.origin }),
          h("div", { text: "To" }), h("div", { text: sel.targets.map((t) => `${t.node} (${({ mirrored: "copied by Samsung sync", superseded: "replaced by a newer clip", paused: "sync is paused" })[t.status] || t.status})`).join(", ") || "nobody" }),
          h("div", { text: "Time" }), h("div", { text: `${clock(sel.ts)}${sel.latency_ms !== null ? `, ${sel.latency_ms} ms` : ""}` }),
          sel.fingerprint && h("div", { text: "Fingerprint" }), sel.fingerprint && h("div", { class: "mono", text: sel.fingerprint }),
          sel.reason && h("div", { text: "Note" }), sel.reason && h("div", { text: sel.reason })));
      if (keepPreview) {
        if (previewFocused) preview.focus({ preventScroll: true });
        preview.scrollTop = previewScroll;
      }
    };
    S.screen.update = render;
    const search = h("input", { placeholder: "Search preview, device, or note", "aria-label": "Search activity", value: S.actQuery });
    search.addEventListener("input", () => { S.actQuery = search.value; historyPage(null, { reset: true }); });
    const seg = h("div", { class: "seg", role: "group", "aria-label": "Filter by type" });
    const buildSeg = () => fill(seg, ACT_FILTERS.map(([k, l]) => h("button", { "aria-pressed": String(S.actFilter === k), text: l,
      onclick: () => { S.actFilter = k; buildSeg(); historyPage(null, { reset: true }); } })));
    buildSeg();
    const header = pageHeader("Activity", "",
      h("button", { class: "btn", onclick: async () => {
        if (!await confirmBox({ title: "Clear Activity history?", body: "This removes saved Activity records, encrypted backup copies, and clips from this session. Original files in your screenshot and camera folders are never deleted.", confirm: "Clear history", danger: true })) return;
        guard(async () => { await api("POST", "/api/activity/clear", {}); historyPage(null, { reset: true }); loadRetBanner(); }, "History cleared")();
      } }, icon("trash"), "Clear history"));
    header.querySelector("div").append(subtitle);
    add(page, restartBanner(), retBanner, header,
      h("div", { class: "row", style: "justify-content:space-between" }, seg, h("label", { class: "srch" }, icon("search", "sm"), search)),
      h("div", { class: "split" }, h("div", { class: "listcol" }, feed), detail), pagination);
    render();
    return page;
  }

  // --------------------------------------------------------------------- logs
  function logsScreen() {
    const page = h("div", { class: "page fill" });
    const box = h("section", { class: "card logwrap", "aria-label": "Log lines", tabindex: "0" });
    const foot = h("div", { class: "row t3", style: "justify-content:space-between;font-size:12px" });
    const expanded = new Set();
    const render = () => {
      const L = S.logs;
      fill(box, );
      if (!L || !L.entries.length) add(box, h("div", { class: "empty", text: L ? "No log lines match." : "Loading..." }));
      else L.entries.forEach((e, idx) => {
        const key = e.ts + e.message;
        add(box, h("div", { class: "ll" }, h("span", { class: "ts", text: e.ts.slice(11) }), h("span", { class: "lv " + e.level, text: e.level }),
          h("span", { class: "nm", text: e.name.replace("copyclip.", "") }),
          h("span", { class: "lm" }, e.message, e.detail && h("button", { class: "tg", text: expanded.has(key) ? "hide details" : "details",
            onclick: () => { expanded.has(key) ? expanded.delete(key) : expanded.add(key); render(); } }), expanded.has(key) && h("pre", { text: e.detail })),
          e.count > 1 && h("span", { class: "rp", text: `x ${e.count.toLocaleString()}` })));
      });
      fill(foot, h("span", { text: L ? `${L.entries.length} shown of ${L.matched.toLocaleString()} matching, ${L.total_lines.toLocaleString()} lines total, ${L.folded_groups} repeated groups folded` : "" }),
        h("label", { class: "row" }, h("input", { type: "checkbox", checked: S.logFollow, onchange: (ev) => { S.logFollow = ev.target.checked; } }), "Follow newest"));
      if (S.logFollow) box.scrollTop = box.scrollHeight;
    };
    S.screen.update = render;
    // render() runs before the page is attached, where scrollTop cannot move yet. Scroll again once it is on screen.
    S.screen.after = () => { if (S.logFollow) box.scrollTop = box.scrollHeight; };
    const seg = (get, set, items, label) => {
      const el = h("div", { class: "seg", role: "group", "aria-label": label });
      const build = () => fill(el, items.map(([k, l]) => h("button", { "aria-pressed": String(get() === k), text: l, onclick: () => { set(k); build(); S.logsKey = ""; pollLogs(true); } })));
      build(); return el;
    };
    const search = h("input", { placeholder: "Filter log lines", "aria-label": "Filter log lines", value: S.logQuery });
    search.addEventListener("input", () => { S.logQuery = search.value; S.logsKey = ""; pollLogs(true); });
    const text = () => (S.logs ? S.logs.entries.map((e) => `${e.ts} ${e.level} ${e.name}: ${e.message}${e.count > 1 ? ` (x${e.count})` : ""}${e.detail ? "\n" + e.detail : ""}`).join("\n") : "");
    const devs = [["", "All devices"], ...configDevices().map((d) => [d.name, d.name])];
    add(page, restartBanner(),
      pageHeader("Logs", "Live diagnostics. Identical repeated errors fold into one line with a count.",
        h("button", { class: "btn", onclick: guard(() => navigator.clipboard.writeText(text()), "Copied") }, icon("copy"), "Copy"),
        h("button", { class: "btn", onclick: () => { const a = h("a", { href: URL.createObjectURL(new Blob([text()], { type: "text/plain" })), download: "copyclip-log.txt" }); a.click(); } }, icon("down"), "Export"),
        h("button", { class: "btn", onclick: () => openFolder("logs") }, icon("folder"), "Open folder"),
        h("button", { class: "btn", onclick: async () => { if (await confirmBox({ title: "Clear the log?", body: "The current log is archived as copyclip.log.1 and a fresh one starts.", confirm: "Clear" })) { await guard(() => api("POST", "/api/logs/clear", {}), "Log cleared")(); S.logsKey = ""; pollLogs(true); } } }, icon("trash"), "Clear")),
      h("div", { class: "row", style: "justify-content:space-between" },
        h("div", { class: "row" }, seg(() => S.logLevel, (k) => { S.logLevel = k; }, [["ALL", "All"], ["INFO", "Info"], ["WARNING", "Warnings"], ["ERROR", "Errors"]], "Minimum level"),
          seg(() => S.logDevice, (k) => { S.logDevice = k; }, devs, "Device")),
        h("label", { class: "srch" }, icon("search", "sm"), search)),
      box, foot);
    render();
    return page;
  }

  // ----------------------------------------------------------------- settings
  async function pickFolder(input, key, set) {
    const r = await guard(() => api("POST", "/api/pick-folder", { initial: input.value }))();
    if (r && r.path) { input.value = r.path; set(r.path); }
  }

  // ------------------------------------------------------------ shortcuts
  // NOTE: Hotkeys save on their own button, because the hub answers per key (active, in use elsewhere) and the owner should see that at once.
  const KEY_NAMES = { " ": "Space", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown", Insert: "Insert", Delete: "Delete" };
  function comboFromEvent(e) {
    if (["Control", "Alt", "Shift", "Meta", "AltGraph"].includes(e.key)) return null;
    let key = null;
    if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
    else if (/^Digit[0-9]$/.test(e.code)) key = e.code.slice(5);
    else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(e.code)) key = e.code;
    else if (KEY_NAMES[e.key]) key = KEY_NAMES[e.key];
    if (!key) return null;
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win"].filter(Boolean);
    return [...mods, key].join("+");
  }
  const STATE_PILL = { registered: ["ok", "Active"], conflict: ["wn", "In use elsewhere"], failed: ["er", "Not active"], disabled: ["mu", "Off"], invalid: ["er", "Ignored"] };
  const ROUTE_LABEL = { overview: "Overview", devices: "Devices", activity: "Activity", logs: "Logs", settings: "Settings" };

  function shortcutsGroup(onChange = () => {}) {
    const box = h("section", { class: "card" }, h("div", { class: "sr" }, h("div", { class: "tx" }, h("span", { text: "Loading shortcuts..." }))));
    const wrap = h("div", { class: "setgroup" }, h("h2", { text: "Keyboard shortcuts" }), box);
    let model = null; // { config, status, actions, defaults, available }
    let draft = null;
    const clone = (x) => JSON.parse(JSON.stringify(x));
    const dirty = () => !!(model && draft && JSON.stringify(draft) !== JSON.stringify(model.config));
    const hasEmptyKeys = () => !!(draft && draft.bindings.some((b) => !b.keys));
    const actionDef = (id) => model.actions.find((a) => a.id === id) || { id, label: id, risk: "navigate" };
    const describe = (b) => {
      const def = actionDef(b.action);
      if (b.action === "open") return `Open ${ROUTE_LABEL[(b.args || {}).route] || "a window"}`;
      if (b.action === "pause") return `Pause sync for ${(b.args || {}).minutes || 15} minutes`;
      return def.label;
    };
    const statusFor = (id) => model.status.find((x) => x.id === id);

    function render() {
      const rows = [];
      rows.push(h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "Use keyboard shortcuts" }),
        h("span", { text: "Global keys that work in any app. They only run actions built into CopyClip." })),
        switchBtn(draft.enabled, "Use keyboard shortcuts", (on) => { draft.enabled = on; render(); })));
      rows.push(h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "Allow shortcuts that send to devices" }),
        h("span", { text: "Needed for Send current clipboard. Off by default, so a key press cannot send data unless you opt in." })),
        switchBtn(draft.allow_egress, "Allow shortcuts that send to devices", async (on) => {
          if (on && !await confirmBox({ title: "Allow sending from a shortcut?", body: "A shortcut set to Send clipboard will copy what is on this PC to your devices when the keys are pressed. Sensitive clips and your blocked patterns still apply.", confirm: "Allow" })) { draft.allow_egress = false; render(); return; }
          draft.allow_egress = on; render();
        })));
      draft.bindings.forEach((b, i) => {
        const st = statusFor(b.id);
        const stale = dirty();
        const rec = h("input", { class: "in mono", style: "width:190px", readonly: true, "aria-label": `Keys for ${describe(b)}. Press Enter, then the new combination.`, value: b.keys, placeholder: "Press the keys" });
        rec.addEventListener("keydown", (e) => {
          if (e.key === "Tab") return;
          if (e.key === "Escape") { rec.value = b.keys; rec.blur(); return; }
          if (e.key === "Enter" && !e.ctrlKey && !e.altKey && !e.metaKey) { rec.value = ""; rec.placeholder = "Press the new combination"; e.preventDefault(); return; }
          const combo = comboFromEvent(e);
          e.preventDefault();
          if (combo) { b.keys = combo; rec.value = combo; render(); }
        });
        const known = !stale && st && STATE_PILL[st.state];
        const pill = known ? h("span", { class: `pl ${STATE_PILL[st.state][0]}`, text: STATE_PILL[st.state][1], title: st.detail || "" }) : h("span", { class: "pl mu", text: "Not saved" });
        const def = actionDef(b.action);
        rows.push(h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: describe(b) }),
          def.risk === "egress" && h("span", { text: "Sends data to your devices." }), st && st.detail && !stale && h("span", { text: st.detail })),
          rec, pill, h("button", { class: "btn ib danger", "aria-label": `Remove the shortcut for ${describe(b)}`, title: "Remove", onclick: () => { draft.bindings.splice(i, 1); render(); } }, icon("trash"))));
      });
      const problems = (model.status || []).filter((x) => x.state === "invalid" && x.detail);
      const adds = [["open:overview", "Open Overview"], ["open:devices", "Open Devices"], ["open:activity", "Open Activity"], ["open:logs", "Open Logs"], ["open:settings", "Open Settings"],
        ["flyout", "Show or hide the quick flyout"], ["pause-toggle", "Pause or resume sync"], ["pause", "Pause sync for 15 minutes"]];
      if (draft.allow_egress) adds.push(["send-clipboard", "Send the current clipboard to devices"]);
      const sel = h("select", { class: "in", "aria-label": "Action for a new shortcut" }, adds.map(([v, l]) => h("option", { value: v, text: l })));
      rows.push(h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "Add a shortcut" }), h("span", { text: "Pick an action, then press the keys. Use two modifiers such as Ctrl+Alt, or the Win key." })), sel,
        h("button", { class: "btn", text: "Add", onclick: () => {
          const [action, arg] = sel.value.split(":");
          const args = action === "open" ? { route: arg } : action === "pause" ? { minutes: 15 } : undefined;
          let n = 1; const base = action === "open" ? `open-${arg}` : action; let id = base;
          while (draft.bindings.some((x) => x.id === id)) id = `${base}-${++n}`;
          draft.bindings.push({ id, keys: "", action, ...(args ? { args } : {}) }); render();
          const inputs = box.querySelectorAll("input.mono"); if (inputs.length) inputs[inputs.length - 1].focus();
        } })));
      if (hasEmptyKeys()) rows.push(h("div", { class: "warnbox" }, icon("alert"), h("span", { text: "Press keys for every shortcut before saving." })));
      if (problems.length) rows.push(h("div", { class: "warnbox" }, icon("alert"), h("span", { text: problems.map((x) => x.detail).join(" ") })));
      if (!model.available) rows.push(h("div", { class: "warnbox" }, icon("alert"), h("span", { text: "Shortcuts are not available in this mode. They run in the tray app." })));
      rows.push(h("div", { class: "sr" }, h("div", { class: "tx" }, h("span", { class: "t3", text: dirty() ? "Unsaved shortcut changes will be saved with Save changes below." : "Shortcuts are active as shown." })),
        h("button", { class: "btn", text: "Reset to defaults", onclick: () => { draft = clone(model.defaults); render(); } })));
      fill(box, rows);
      onChange();
    }

    async function load() {
      model = await api("GET", "/api/hotkeys");
      draft = clone(model.config);
      render();
    }
    async function save() {
      if (!dirty()) return { ok: true };
      try {
        model = await api("PUT", "/api/hotkeys", draft);
        draft = clone(model.config); render();
        const bad = model.status.filter((x) => x.state === "conflict" || x.state === "failed").length;
        return { ok: true, warning: bad ? `${plural(bad, "shortcut is", "shortcuts are")} in use elsewhere` : null };
      } catch (e) {
        return { ok: false, error: (e.problems && e.problems[0]) || e.message };
      }
    }
    function discard() {
      if (!model) return;
      draft = clone(model.config);
      render();
    }
    load().catch((e) => fill(box, h("div", { class: "sr" }, h("div", { class: "tx err" }, icon("alert", "sm"), e.message))));
    return { el: wrap, dirty, valid: () => !hasEmptyKeys(), problem: () => hasEmptyKeys() ? "Press keys for every shortcut before saving." : null, save, discard };
  }

  // ---------------------------------------------------------- backup, restore
  const errorText = (e) => (e.problems && e.problems.length ? e.problems.join(". ") : e.message);
  // Password hashing takes a moment, so the button shows that it is working and cannot be pressed twice.
  async function busy(button, label, work) {
    const was = button.textContent;
    button.disabled = true; button.textContent = label;
    try { return await work(); } finally { button.disabled = false; button.textContent = was; }
  }

  function backupDialog() {
    dialog((dlg) => {
      const first = h("input", { class: "in", type: "password", autocomplete: "new-password", "aria-label": "Password" });
      const again = h("input", { class: "in", type: "password", autocomplete: "new-password", "aria-label": "Repeat the password" });
      const errBox = h("div", { class: "err", role: "alert", hidden: true });
      let logs = false;
      const complain = (text) => { errBox.hidden = false; fill(errBox, icon("alert", "sm"), text); };
      const save = async (ev) => {
        const button = ev.currentTarget;
        errBox.hidden = true;
        const password = first.value;
        if (password && password.length < 8) return complain("The password needs at least 8 characters.");
        if (password !== again.value) return complain("The two passwords do not match.");
        try {
          const day = new Date().toISOString().slice(0, 10);
          const { path } = await api("POST", "/api/pick-file", { save: true, suggested: `CopyClip-backup-${day}.ccbackup` });
          if (!path) return;
          let theme = "system";
          try { theme = localStorage.getItem("cc_theme") || "system"; } catch (_) { /* storage blocked */ }
          const r = await busy(button, "Saving...", () => api("POST", "/api/backup/export", { path, password, include_logs: logs, ui: { theme } }));
          dlg.close();
          toast(r.has_pairing_key ? "Backup saved, encrypted, with the pairing key" : "Backup saved without the pairing key");
        } catch (e) { complain(errorText(e)); }
      };
      dlg.append(
        h("div", { class: "dlg-h" }, h("h1", { text: "Back up CopyClip" }), h("div", { class: "hint", text: "Settings, devices, and shortcuts in one file. Saved Activity history and retention consent are excluded." })),
        h("div", { class: "dlg-b" },
          h("label", { class: "f" }, "Password (recommended)", first, h("span", { class: "hint", text: "With a password the file is encrypted and carries the pairing key. Without one it is readable by anyone and has no key. A forgotten password cannot be recovered." })),
          h("label", { class: "f" }, "Repeat the password", again),
          h("div", { class: "row", style: "justify-content:space-between" },
            h("div", {}, h("b", { style: "font-weight:500;font-size:13px", text: "Include logs" }), h("div", { class: "hint", text: "Diagnostic lines, with device addresses. No copied text." })),
            switchBtn(logs, "Include logs", (v) => { logs = v; })),
          errBox),
        h("div", { class: "dlg-f" },
          h("button", { class: "btn", text: "Cancel", onclick: () => dlg.close() }),
          h("button", { class: "btn pri", text: "Choose where to save", onclick: save })));
    });
  }

  function askBackupPassword(path) {
    return new Promise((resolve) => {
      dialog((dlg) => {
        let result = null;
        const input = h("input", { class: "in", type: "password", autocomplete: "current-password", "aria-label": "Backup password" });
        const errBox = h("div", { class: "err", role: "alert", hidden: true });
        const button = h("button", { class: "btn pri", text: "Open", onclick: () => open() });
        const open = async () => {
          if (!input.value || button.disabled) return;
          try {
            const r = await busy(button, "Opening...", () => api("POST", "/api/backup/preview", { path, password: input.value }));
            if (r.state === "ready") { result = { password: input.value, summary: r.summary }; return dlg.close(); }
            errBox.hidden = false; fill(errBox, icon("alert", "sm"), "Wrong password, or the file was changed.");
          } catch (e) { errBox.hidden = false; fill(errBox, icon("alert", "sm"), errorText(e)); }
        };
        input.addEventListener("keydown", (e) => { if (e.key === "Enter") open(); });
        dlg.append(
          h("div", { class: "dlg-h" }, h("h1", { text: "This backup is protected" })),
          h("div", { class: "dlg-b" }, h("label", { class: "f" }, "Password", input), errBox),
          h("div", { class: "dlg-f" },
            h("button", { class: "btn", text: "Cancel", onclick: () => dlg.close() }),
            button));
        dlg.addEventListener("close", () => resolve(result));
      });
    });
  }

  function backupFacts(m) {
    const when = m.created ? new Date(m.created * 1000).toLocaleString() : "an unknown date";
    const lines = [`Made ${when} by CopyClip ${m.app_version || "(unknown version)"}.`,
      m.devices.length ? "Devices: " + m.devices.map((d) => `${d.name} (${d.address})`).join(", ") + "." : "No devices.",
      m.shortcuts === null ? "Shortcuts: the defaults." : `Shortcuts: ${m.shortcuts}.`,
      m.has_pairing_key ? "Pairing key: included, it replaces this PC's key." : "Pairing key: not included, this PC keeps its own."];
    if (m.screenshot_folder) lines.push(`Screenshot folder: ${m.screenshot_folder}.`);
    if (m.shortcuts_may_send) lines.push("A shortcut is allowed to send your clipboard to devices.");
    if (m.syncs_sensitive) lines.push("Passwords and other sensitive clips are synced.");
    lines.push("Restore only a file you made yourself. Your clipboard will be sent to the devices listed above. A copy of the current settings is kept, and CopyClip restarts.");
    return lines;
  }

  async function restoreBackup() {
    try {
      const { path } = await api("POST", "/api/pick-file", { save: false });
      if (!path) return;
      let password = "";
      let preview = await api("POST", "/api/backup/preview", { path });
      if (preview.state === "needs_password") {
        const opened = await askBackupPassword(path);
        if (!opened) return;
        ({ password } = opened);
        preview = { state: "ready", summary: opened.summary };
      }
      if (!await confirmBox({ title: "Replace your settings with this backup?", body: backupFacts(preview.summary), confirm: "Restore and restart", danger: true })) return;
      const r = await api("POST", "/api/backup/restore", { path, password });
      if (r.ui && r.ui.theme) applyTheme(r.ui.theme);
      if (r.restarting) showRestarting(); else toast("Restored. Restart CopyClip to apply it.");
    } catch (e) { toast(errorText(e), "er"); }
  }

  // ------------------------------------------------------------------ updates
  // "4.0.0-alpha.2" as comparable parts. A release without a suffix ranks above its pre-releases.
  function versionParts(tag) {
    const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([a-z]+)\.?(\d+)?)?$/i.exec(String(tag || "").trim());
    return m ? [+m[1], +m[2], +m[3], m[4] ? 0 : 1, (m[4] || "").toLowerCase(), +(m[5] || 0)] : null;
  }
  function isNewer(a, b) {
    const x = versionParts(a), y = versionParts(b);
    if (!x || !y) return false;
    for (let i = 0; i < x.length; i++) if (x[i] !== y[i]) return x[i] > y[i];
    return false;
  }
  // One anonymous request, made only when the button is pressed. Nothing about this PC or CopyClip is sent with it.
  async function newestRelease(current) {
    const r = await fetch("https://api.github.com/repos/Arora-Sir/CopyClip/releases?per_page=15", { credentials: "omit", referrerPolicy: "no-referrer", cache: "no-store" });
    if (!r.ok) throw new Error(r.status === 403 ? "GitHub asks to try again later." : `GitHub answered ${r.status}.`);
    const stableOnly = versionParts(current) && versionParts(current)[3] === 1;
    const best = (await r.json()).filter((x) => !x.draft && (!stableOnly || !x.prerelease) && isNewer(x.tag_name, current))
      .sort((a, b) => (isNewer(a.tag_name, b.tag_name) ? -1 : 1))[0];
    if (!best) return null;
    // NOTE: GitHub reports a SHA-256 for every release file, so the installer's hash can be shown without downloading it.
    const setup = (best.assets || []).find((a) => /_x64-setup\.exe$/.test(a.name));
    const digest = setup && /^sha256:[0-9a-f]{64}$/.test(setup.digest || "") ? setup.digest.slice(7) : "";
    return { tag: best.tag_name, digest };
  }

  function updateGroup() {
    if (!S.status || S.status.hotkeys === undefined) return null;
    const current = S.status.version;
    const text = h("span", { text: `You have ${current}. Asks GitHub only when you press the button.`, role: "status" });
    const hash = h("code", { style: "display:block;word-break:break-all;user-select:text" });
    const actions = h("div", { class: "row", style: "gap:8px" });
    const check = h("button", { class: "btn", text: "Check for updates" });
    check.addEventListener("click", async () => {
      check.disabled = true; text.textContent = "Checking...";
      try {
        const found = await newestRelease(current);
        text.textContent = found ? `${found.tag} is available. You have ${current}.` : `${current} is the newest version.`;
        hash.textContent = found && found.digest ? `Installer SHA-256: ${found.digest}` : "";
        actions.querySelectorAll(".found").forEach((b) => b.remove());
        if (found) {
          actions.append(h("button", { class: "btn pri found", text: "Download installer", onclick: guard(() => api("POST", "/api/releases/installer", { tag: found.tag })) }));
          actions.append(h("button", { class: "btn found", text: "Release page", onclick: guard(() => api("POST", "/api/releases/open", {})) }));
        }
      } catch (e) { text.textContent = `Could not check. ${e.message}`; }
      check.disabled = false;
    });
    actions.append(check);
    return h("div", { class: "setgroup" }, h("h2", { text: "Updates" }), h("section", { class: "card" },
      h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "New version" }), text, hash), actions)));
  }

  function backupGroup() {
    // Only the Rust build reports shortcuts, and only it has these actions.
    if (!S.status || S.status.hotkeys === undefined) return null;
    return h("div", { class: "setgroup" }, h("h2", { text: "Backup and restore" }), h("section", { class: "card" },
      h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "Back up" }), h("span", { text: "Save settings, devices and shortcuts to one file, with a password and logs if you want them." })),
        h("button", { class: "btn", text: "Back up...", onclick: backupDialog })),
      h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: "Restore" }), h("span", { text: "Replace the settings on this PC with a backup. You see what is in it first." })),
        h("button", { class: "btn", text: "Restore...", onclick: restoreBackup }))));
  }

  function historySettings(onChange = () => {}) {
    const status = h("span", { class: "pl mu", role: "status", text: "Loading…" });
    const draftNote = h("span", { class: "history-status", role: "status", text: "" });
    let isEnabled = false;
    let saved;
    let current;
    let draft;
    let busy = false;
    let errorMsg = null;
    const invalid = new Set();
    const enabled = switchBtn(false, "Save Activity on this PC", (on) => { isEnabled = on; invalid.clear(); errorMsg = null; render(); }, true);
    const restart = switchBtn(false, "Clear on full Windows restart", (on) => { draft.until_restart = on; errorMsg = null; updateNote(); }, true);
    const images = switchBtn(false, "Keep encrypted backup copies of images", (on) => { draft.save_images = on; errorMsg = null; render(); }, true);
    const sliders = h("div", { class: "history-limits", hidden: true });
    const optRow = (title, desc, sw) => h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: title }), h("span", { text: desc })), sw);
    const options = h("div", { class: "history-options", hidden: true },
      optRow("Clear on full Windows restart", "Removes saved Activity records after a full Windows restart. App restarts and updates keep them within your limits.", restart),
      optRow("Keep encrypted backup copies of images", "Saves a separate encrypted copy (up to 16 MB) inside Activity so previews still work if you delete the file from your screenshots folder. Original files are never deleted.", images));
    const defaults = h("button", { class: "btn", text: "Use recommended", hidden: true });
    const formatDays = (x) => x === 0 ? "No time limit" : `${x} ${x === 1 ? "day" : "days"}`;
    const formatMB = (x) => x >= 1000 ? `${x / 1000} GB` : `${x} MB`;
    const slider = (title, name, stops, format, min, max, unit, hint) => {
      const values = [...new Set([...stops, draft[name], current.recommended[name]])].sort((a, b) => (a || Infinity) - (b || Infinity));
      const input = h("input", {
        type: "range", min: 0, max: values.length - 1, value: values.indexOf(draft[name]), "aria-label": title,
        "aria-valuetext": format(draft[name]), disabled: busy,
      });
      const value = h("output", { class: "mono", text: format(draft[name]) });
      const exact = h("input", {
        class: "in history-exact", type: "number", min, max, step: 1, value: draft[name], disabled: busy,
        "aria-label": `Exact ${title.toLowerCase()} in ${unit}`,
      });
      input.addEventListener("input", () => {
        draft[name] = values[Number(input.value)];
        exact.value = draft[name];
        exact.removeAttribute("aria-invalid");
        invalid.delete(name);
        errorMsg = null;
        value.textContent = format(draft[name]);
        input.setAttribute("aria-valuetext", value.textContent);
        updateNote();
      });
      exact.addEventListener("input", () => {
        const n = exact.valueAsNumber;
        if (!Number.isInteger(n) || n < min || n > max) {
          invalid.add(name);
          exact.setAttribute("aria-invalid", "true");
        } else {
          invalid.delete(name);
          exact.removeAttribute("aria-invalid");
          draft[name] = n;
          errorMsg = null;
          value.textContent = format(n);
          const nearest = n === 0 ? values.indexOf(0) : values.reduce((best, stop, i) =>
            stop !== 0 && Math.abs(stop - n) < Math.abs(values[best] - n) ? i : best, 0);
          input.value = nearest;
          input.setAttribute("aria-valuetext", format(values[nearest]));
        }
        updateNote();
      });
      return h("div", { class: "history-limit" },
        h("div", { class: "row" }, h("b", { text: title }), value),
        input,
        h("div", { class: "row" }, h("label", { class: "row exact-row" }, exact, h("span", { class: "t3", text: unit })),
          h("span", { class: "t3", text: `Recommended ${format(current.recommended[name])}` })),
        h("span", { class: "hint-line", text: hint }));
    };
    const value = () => isEnabled ? draft : null;
    const dirty = () => current !== undefined && JSON.stringify(saved) !== JSON.stringify(value());
    const valid = () => !(isEnabled && invalid.size > 0);
    const problem = () => !valid() ? "Enter a valid number for Activity history limits." : null;
    const formatUsed = (bytes) => bytes > 0 && bytes < 10000 ? "< 0.01 MB used" : `${formatMB(+(bytes / 1000000).toFixed(2))} used`;
    const updateStatus = () => {
      if (!current) return;
      if (current.problem) { status.className = "pl wn"; status.textContent = "Unavailable"; }
      else if (!saved && isEnabled) { status.className = "pl wn"; status.textContent = "Will turn on"; }
      else if (saved && !isEnabled) { status.className = "pl wn"; status.textContent = "Will turn off"; }
      else if (saved && dirty()) { status.className = "pl wn"; status.textContent = `${formatUsed(current.used_bytes)} (unsaved)`; }
      else if (saved) { status.className = "pl ok"; status.textContent = formatUsed(current.used_bytes); }
      else { status.className = "pl mu"; status.textContent = "Current session only"; }
    };
    const updateNote = () => {
      updateStatus();
      if (errorMsg) draftNote.textContent = errorMsg;
      else if (!valid()) draftNote.textContent = problem();
      else if (dirty()) draftNote.textContent = "Unsaved changes will be saved with Save changes below.";
      else if (saved) draftNote.textContent = "Pointers and text stay encrypted in state/activity/history.sqlite3.";
      else draftNote.textContent = "Nothing is saved to disk while off.";
      onChange();
    };
    const render = () => {
      if (!current) return;
      enabled.disabled = busy;
      enabled.setAttribute("aria-checked", String(isEnabled));
      sliders.hidden = !isEnabled;
      defaults.hidden = sliders.hidden;
      defaults.disabled = busy;
      options.hidden = sliders.hidden;
      restart.disabled = images.disabled = busy;
      restart.setAttribute("aria-checked", String(draft.until_restart));
      images.setAttribute("aria-checked", String(draft.save_images));
      const storageHint = draft.save_images ? "512 MB or 1 GB is recommended for backup copies." : "Text and image pointers use very little space.";
      fill(sliders,
        slider("Keep clips for", "days", [1, 3, 7, 14, 30, 60, 90, 180, 365, 0], formatDays, 0, 365, "days", "Enter 0 for no time limit."),
        slider("Storage limit", "storage_mb", [64, 128, 256, 512, 1000, 2000, 5000, 10000], formatMB, 64, 10000, "MB", storageHint),
        h("p", { class: "history-note", text: "Age and storage limits apply separately. When full, oldest saved entries are removed first. Original screenshot and camera files are never deleted." }));
      updateNote();
    };
    const load = (data) => {
      current = data;
      const normalize = (p) => ({ days: p.days, storage_mb: p.storage_mb, until_restart: !!p.until_restart, save_images: !!p.save_images });
      saved = data.policy ? normalize(data.policy) : null;
      draft = saved ? { ...saved } : normalize(current.recommended);
      isEnabled = saved !== null;
      invalid.clear();
      errorMsg = null;
      if (data.problem) errorMsg = data.problem;
      render();
    };
    defaults.addEventListener("click", () => {
      draft.days = current.recommended.days;
      draft.storage_mb = current.recommended.storage_mb;
      invalid.clear();
      errorMsg = null;
      render();
    });
    async function confirmIfNeeded() {
      if (!dirty()) return true;
      const policy = value() && { ...draft };
      const reduced = saved && (!policy || (policy.days || Infinity) < (saved.days || Infinity) || policy.storage_mb < saved.storage_mb ||
        (policy.until_restart && !saved.until_restart) || (saved.save_images && !policy.save_images));
      if (reduced && !await confirmBox({
        title: policy ? (saved.save_images && !policy.save_images && !((policy.days || Infinity) < (saved.days || Infinity) || policy.storage_mb < saved.storage_mb || (policy.until_restart && !saved.until_restart)) ? "Remove encrypted image backup copies?" : "Apply shorter history limits?") : "Stop saving Activity?",
        body: policy
          ? [policy.until_restart && !saved.until_restart ? "Clips from earlier or unverified Windows boot sessions will be removed." : ((policy.days || Infinity) < (saved.days || Infinity) || policy.storage_mb < saved.storage_mb) ? "Saved entries outside the new limits will be removed." : null,
              saved.save_images && !policy.save_images ? "Encrypted backup copies inside Activity will be removed to free space. Original files in your screenshot and camera folders will not be deleted." : null].filter(Boolean)
          : "Saved Activity records and backup copies will be removed. Original files in your screenshot and camera folders will not be deleted.",
        confirm: policy && saved.save_images && !policy.save_images ? "Remove backup copies" : "Apply", danger: true,
      })) return false;
      if (!saved && policy && !await confirmBox({
        title: "Save Activity on this PC?",
        body: policy.save_images
          ? "New eligible details, text, encrypted image pointers, and separate encrypted image backup copies (up to 16 MB each) are saved in this profile. Sensitive clips stay in memory only. Original files are never deleted."
          : "New eligible details, text, and encrypted pointers to your screenshot and camera files are saved in this profile. Sensitive clips stay in memory only. Original files are never deleted.",
        confirm: "Enable saving",
      })) return false;
      if (saved && policy?.save_images && !saved.save_images && !await confirmBox({
        title: "Keep encrypted backup copies of images?",
        body: "CopyClip will save a second, encrypted copy of new eligible images (up to 16 MB each) inside the Activity database. Original files in your screenshot and camera folders stay separate and are never deleted by Activity. Backup copies count toward your storage limit.",
        confirm: "Keep backup copies",
      })) return false;
      return true;
    }
    async function save() {
      if (!dirty()) return { ok: true };
      const policy = value() && { ...draft };
      busy = true;
      render();
      try {
        load(await api("POST", "/api/activity/retention", { policy }));
        S.eventsKey = "";
        return { ok: true };
      } catch (error) {
        errorMsg = error.message;
        return { ok: false, error: error.message };
      } finally {
        busy = false;
        render();
      }
    }
    function discard() {
      if (!current) return;
      const normalize = (p) => ({ days: p.days, storage_mb: p.storage_mb, until_restart: !!p.until_restart, save_images: !!p.save_images });
      draft = saved ? { ...saved } : normalize(current.recommended);
      isEnabled = saved !== null;
      invalid.clear();
      errorMsg = null;
      render();
    }
    api("GET", "/api/activity/retention").then(load).catch((err) => { status.className = "pl er"; status.textContent = "Error"; draftNote.textContent = err.message; });
    const el = h("div", { class: "setgroup" }, h("h2", { text: "Activity history" }), h("section", { class: "card" },
      h("div", { class: "sr" },
        h("div", { class: "tx" }, h("b", { text: "Save Activity on this PC" }), h("span", { text: "Encrypts and saves new clip details, text, and image file pointers locally. Sensitive clips stay in memory only." })),
        status, enabled),
      sliders, options,
      h("div", { class: "history-actions" }, draftNote, h("div", { class: "history-btns" }, defaults))));
    return { el, dirty, valid, problem, confirmIfNeeded, save, discard };
  }

  function settingsScreen() {
    const cfg = S.config.config;
    const restartKeys = new Set(S.config.restart_keys);
    const draft = {};
    const bad = {};
    const rows = {};
    const get = (k) => (k in draft ? draft[k] : cfg[k]);
    const set = (k, v) => {
      if (JSON.stringify(v) === JSON.stringify(cfg[k])) delete draft[k]; else draft[k] = v;
      refresh();
    };
    const bar = h("div", { class: "savebar", role: "status", hidden: true });
    const problemsBox = h("div", { class: "banner er", role: "alert", hidden: true });
    const tag = (k) => restartKeys.has(k) ? h("span", { class: "pl mu", style: "margin-left:8px", text: "Needs restart" }) : null;
    const row = (k, title, desc, ...controls) => {
      const r = h("div", { class: "sr", "data-key": k }, h("div", { class: "tx" }, h("b", {}, title, tag(k)), desc && h("span", { text: desc })), controls);
      rows[k] = r; return r;
    };
    const swRow = (k, title, desc, confirmOn, afterToggle) => {
      const b = switchBtn(get(k), title, async (on) => {
        if (on && confirmOn && !await confirmBox(confirmOn)) { b.setAttribute("aria-checked", "false"); return; }
        set(k, on);
        if (afterToggle) afterToggle(on);
      });
      return row(k, title, desc, b);
    };
    const numRow = (k, title, desc, { unit, scale = 1, width = 90, int = true, min = 0, max = Infinity } = {}) => {
      const inp = h("input", { class: "in mono", style: `width:${width}px`, inputmode: "decimal", "aria-label": title, value: String(+(get(k) / scale).toFixed(2)) });
      inp.addEventListener("input", () => {
        const n = Number(inp.value.trim());
        const valid = inp.value.trim() !== "" && Number.isFinite(n) && n >= min && n <= max && (!int || Number.isInteger(n));
        if (!valid) { bad[k] = true; inp.setAttribute("aria-invalid", "true"); refresh(); return; }
        delete bad[k]; inp.removeAttribute("aria-invalid");
        set(k, int ? Math.round(n * scale) : n * scale);
      });
      return row(k, title, desc, inp, unit && h("span", { class: "unit", text: unit }));
    };
    const textRow = (k, title, desc, placeholder = "", width = 300) => {
      const inp = h("input", { class: "in", style: `width:${width}px`, "aria-label": title, value: get(k) || "", placeholder });
      inp.addEventListener("input", () => set(k, inp.value.trim()));
      return row(k, title, desc, inp);
    };
    const pathRow = (k, title, desc, placeholder = "") => {
      const inp = h("input", { class: "in", style: "width:300px", "aria-label": title, value: get(k) || "", placeholder });
      inp.addEventListener("input", () => set(k, inp.value.trim()));
      return row(k, title, desc, inp, h("button", { class: "btn", text: "Browse", onclick: () => pickFolder(inp, k, (v) => set(k, v)) }));
    };
    const selRow = (k, title, desc, options) => {
      const sel = h("select", { class: "in", "aria-label": title }, options.map(([v, l]) => h("option", { value: v, text: l })));
      sel.value = get(k); sel.addEventListener("change", () => set(k, sel.value));
      return row(k, title, desc, sel);
    };

    let deps = () => {};
    // sensitive rows need cross-dependencies
    const sens = swRow("allow_sensitive", "Sync one-time codes and password-manager copies",
      "Hidden from Win+V history and cloud clipboard. Never saved to disk. Auto-clears after the timer below.", {
        title: "Sync sensitive clips?",
        body: ["This syncs 2FA codes, Authenticator tiles and password-manager copies across your devices.",
          "Protections: they auto-clear after the timer, stay out of Win+V history, are blocked from Microsoft cloud clipboard, and are never saved to disk.",
          "Caution: any app running as you can read the Windows clipboard while a code is on it."], confirm: "Enable" }, () => deps());
    const wipe = numRow("sensitive_wipe_s", "Clear the clipboard after", "On every device, once the clip has been delivered.", { unit: "seconds", width: 70, int: false, min: 1 });
    const direct = swRow("direct_password_sync", "Keep passwords in history instead (direct mode)", "Turns off auto-clear and shows passwords in Win+V as plain text.", {
      title: "Enable direct password mode?",
      body: ["Passwords will appear in Windows Clipboard History (Win+V) as plain text and will not be cleared automatically.", "Passwords copied from your password manager will stay on the clipboard until you replace them."], confirm: "Enable direct mode" });
    deps = () => {
      const on = !!get("allow_sensitive");
      [wipe, direct].forEach((r) => { r.classList.toggle("off", !on); r.querySelectorAll("input,button").forEach((c) => { c.disabled = !on; }); });
      if (!on && get("direct_password_sync")) { set("direct_password_sync", false); direct.querySelector(".sw").setAttribute("aria-checked", "false"); }
    };

    // key row
    const keyBox = h("div", { class: "mono t3", style: "overflow-wrap:anywhere;max-width:420px" });
    const keyAge = h("span", { text: "" });
    const keyRow = row("_key", "Shared key", "", h("button", { class: "btn", text: "Reveal", onclick: async (e) => {
      if (keyBox.textContent) { keyBox.textContent = ""; e.target.textContent = "Reveal"; return; }
      const r = await guard(() => api("GET", "/api/key?reveal=1"))(); if (r) { keyBox.textContent = r.key; e.target.textContent = "Hide"; }
    } }), h("button", { class: "btn", text: "Rotate key", onclick: async () => {
      if (!await confirmBox({ title: "Rotate the shared key?", body: "A new key is generated and sent to connected devices right away. Devices that are offline get it when they reconnect.", confirm: "Rotate" })) return;
      const r = await guard(() => api("POST", "/api/key/rotate", {}), (x) => `Key rotated. ${plural(x.updated_devices.length, "device", "devices")} updated.`)();
      if (r) loadKey();
    } }));
    keyRow.querySelector(".tx").append(keyAge, keyBox);
    const loadKey = async () => { const k = await guard(() => api("GET", "/api/key"))(); if (k) keyAge.textContent = k.exists ? `Created ${k.age_days} days ago. Use Reveal to copy it into a new device.` : "No key yet. Rotate to create one."; keyBox.textContent = ""; };
    loadKey();

    const themeSel = h("select", { class: "in", "aria-label": "App theme" }, [["system", "Use system setting"], ["light", "Light"], ["dark", "Dark"]].map(([v, l]) => h("option", { value: v, text: l })));
    try { themeSel.value = localStorage.getItem("cc_theme") || "system"; } catch (_) { /* storage blocked */ }
    themeSel.addEventListener("change", () => { applyTheme(themeSel.value); });

    const pathsDraft = () => ({ ...(get("device_screenshot_paths") || {}) });
    const devicePaths = configDevices().map((d) => {
      const inp = h("input", { class: "in", style: "width:300px", "aria-label": `Screenshot folder for ${d.name}`, value: (get("device_screenshot_paths") || {})[d.name] || "", placeholder: "Use the default folder" });
      const applyPath = (v) => { const p = pathsDraft(); if (v) p[d.name] = v; else delete p[d.name]; set("device_screenshot_paths", p); };
      inp.addEventListener("input", () => applyPath(inp.value.trim()));
      return h("div", { class: "sr" }, h("div", { class: "tx" }, h("b", { text: `${deviceLabel(d.name, d)} screenshots` }), h("span", { text: "Optional override for this device." })), inp,
        h("button", { class: "btn", text: "Browse", onclick: () => pickFolder(inp, "device_screenshot_paths", applyPath) }));
    });

    const group = (title, ...kids) => h("div", { class: "setgroup" }, h("h2", { text: title }), h("section", { class: "card" }, kids));
    let saving = false;
    const historyCtrl = historySettings(() => refresh());
    const shortcutsCtrl = shortcutsGroup(() => refresh());

    const dirtySections = () => {
      const list = [];
      if (Object.keys(draft).length > 0) list.push("Settings");
      if (historyCtrl.dirty()) list.push("Activity history");
      if (shortcutsCtrl.dirty()) list.push("Keyboard shortcuts");
      return list;
    };
    const isDirty = () => dirtySections().length > 0;
    const totalChanges = () => Object.keys(draft).length + (historyCtrl.dirty() ? 1 : 0) + (shortcutsCtrl.dirty() ? 1 : 0);
    const firstProblem = () => (Object.keys(bad).length > 0 ? "Fix highlighted values before saving." : null) || historyCtrl.problem() || shortcutsCtrl.problem();
    S.settingsDirty = isDirty;

    function refresh() {
      const sections = dirtySections();
      const count = totalChanges();
      const problem = firstProblem();
      const show = count > 0 || !!problem;
      bar.hidden = !show;
      const hint = problem || (sections.length ? `Pending in ${sections.join(", ")}. Changes apply live unless tagged Needs restart.` : "");
      fill(bar, h("div", { class: "savebar-inner" },
        h("div", { class: "tx" }, h("b", { text: count ? plural(count, "unsaved change", "unsaved changes") : "Check invalid settings" }),
          hint && h("span", { text: hint })),
        h("button", { class: "btn", text: "Discard", disabled: saving || !count, onclick: () => { historyCtrl.discard(); shortcutsCtrl.discard(); settingsRoute(); } }),
        h("button", { class: "btn pri", text: saving ? "Saving..." : "Save changes", disabled: saving || !count || !!problem, onclick: save })));
    }
    async function save() {
      problemsBox.hidden = true;
      document.querySelectorAll(".sr .err").forEach((x) => x.remove());
      if (draft.activity_previews === false && cfg.activity_previews !== false) {
        if (!await confirmBox({
          title: "Turn off text previews in Activity?",
          body: "Saved and current text previews and full text will be permanently removed from Activity. Image pointers and original files stay untouched.",
          confirm: "Remove text previews", danger: true,
        })) return;
      }
      if (!await historyCtrl.confirmIfNeeded()) return;
      saving = true;
      refresh();
      let configOk = true;
      let restartAdded = false;
      let shortcutWarning = null;
      const failures = [];
      try {
        if (Object.keys(draft).length > 0) {
          try {
            const r = await api("PUT", "/api/config", draft);
            r.restart_required.forEach((k) => { S.restart.add(k); restartAdded = true; });
            await loadConfig();
            Object.keys(draft).forEach((k) => delete draft[k]);
          } catch (e) {
            configOk = false;
            const unmatched = [];
            (e.problems.length ? e.problems : [e.message]).forEach((p) => {
              const key = p.split(" ")[0].replace(/\[.*$/, "");
              const r = rows[key];
              if (r) { r.append(h("div", { class: "err", style: "flex-basis:100%" }, icon("alert", "sm"), p)); const i = r.querySelector("input"); if (i) i.setAttribute("aria-invalid", "true"); }
              else unmatched.push(p);
            });
            if (unmatched.length) { problemsBox.hidden = false; fill(problemsBox, icon("alert"), h("div", { class: "grow", text: unmatched.join(". ") })); }
            failures.push("Settings");
          }
        }
        const hRes = await historyCtrl.save();
        if (!hRes.ok) failures.push(hRes.error || "Activity history");
        const sRes = await shortcutsCtrl.save();
        if (!sRes.ok) failures.push(sRes.error || "Keyboard shortcuts");
        else if (sRes.warning) shortcutWarning = sRes.warning;
      } finally {
        saving = false;
      }
      if (failures.length) {
        toast(`Could not save: ${failures.join(", ")}`, "er");
        refresh();
        return;
      }
      if (configOk && !historyCtrl.dirty() && !shortcutsCtrl.dirty()) {
        toast(restartAdded ? "Saved. Some changes need a restart." : shortcutWarning ? `Saved. ${shortcutWarning}` : "Saved and applied", shortcutWarning ? "wn" : "ok");
        settingsRoute();
      }
    }

    const inner = h("div", { class: "page" }, restartBanner(), pageHeader("Settings"), problemsBox,
      group("General",
        row("_theme", "App theme", "Follows your Windows setting by default.", themeSel),
        swRow("autostart", "Start CopyClip when I sign in", "Adds a per-user startup entry. No administrator rights needed."),
        selRow("tray_left_click", "Clicking the tray icon opens", "Right-click always shows the full menu.", [["window", "The CopyClip window"], ["flyout", "A quick flyout"]]),
        swRow("activity_previews", "Show text previews in Activity", "Turn this off to remove saved and current text previews and full text from Activity.")),
      historyCtrl.el,
      shortcutsCtrl.el,
      group("Sync",
        swRow("allow_images", "Sync images and screenshots", "Turn off to send text only."),
        numRow("max_image_bytes", "Largest image to send", "Bigger images are skipped, never cut short. 1 to 1024 MB.", { unit: "MB", scale: 1048576, width: 80, int: true, min: 1, max: 1024 }),
        numRow("max_chars", "Largest text clip", "Longer text is skipped and logged. Up to 50,000,000.", { unit: "characters", width: 110, min: 1, max: 50000000 }),
        swRow("allow_recopy", "Copy again to refresh", "Copying the same text twice resends it to every device."),
        swRow("adopt_on_connect", "Take a device's clipboard when it connects", "Off keeps what you just copied on this PC."),
        swRow("filter_screenshot_previews", "Ignore screenshot preview images", "Samsung adds a small preview next to each screenshot. Images under 60 KB wait 2.5 seconds so the preview can be dropped. Turn off to sync every small image at once.")),
      group("Sensitive clips", sens, wipe, direct,
        h("div", { class: "warnbox" }, icon("alert"), h("span", { text: "Any app running as you can read the clipboard while a code is on it. Direct mode makes this permanent, so a confirmation appears when you turn it on." }))),
      group("Storage",
        swRow("screenshot_backup_include_devices", "Save synced screenshots to this PC", "Screenshots taken on devices are saved to the folder below."),
        pathRow("screenshot_backup_dir", "Screenshot folder", "Empty turns off saving. Where synced and local screenshots go.", "C:\\Users\\you\\Pictures\\Screenshots"),
        swRow("screenshot_device_subfolders", "One subfolder per device", "Saves into the folder above, under each device's name."),
        devicePaths,
        swRow("screenshot_exclude_from_history", "Keep synced images out of Win+V history", "Stops a large image evicting other history entries."),
        swRow("camera_backup", "Back up camera photos", "DCIM/Camera from your devices, into the folder below."),
        pathRow("camera_backup_dir", "Camera photos folder", "Empty uses a Camera subfolder of the screenshot folder."),
        swRow("camera_device_subfolders", "One camera subfolder per device")),
      group("Network and security",
        numRow("push_port", "Listening port for Send Clip", "Devices dial in here when this PC cannot reach them. 1024 to 65535.", { width: 90, min: 1024, max: 65535 }),
        numRow("ack_timeout_s", "Wait for a device to confirm a write", "Longer is more forgiving on a slow network.", { unit: "seconds", width: 80, int: false, min: 0.5 }),
        textRow("hub_ip", "This PC's address for devices", "Leave empty to detect the Tailscale address automatically.", "100.x.x.x", 180),
        selRow("log_level", "Log detail", "Debug shows every routing step and grows the log fast.", [["DEBUG", "Debug"], ["INFO", "Info"], ["WARNING", "Warnings"], ["ERROR", "Errors only"]]),
        keyRow),
      backupGroup(),
      updateGroup());
    const scroll = h("div", { class: "settings-scroll" }, inner);
    const wrap = h("div", { class: "settings-shell-wrap", style: "display:flex;flex-direction:column;flex:1 1 0;min-height:0" }, scroll, bar);
    refresh(); deps();
    return wrap;
  }

  // ------------------------------------------------------------------- flyout
  function flyoutScreen() {
    const st = S.status;
    const page = h("div", { class: "page" });
    if (!st) { add(page, h("div", { class: "skeleton" })); return page; }
    const sm = summary();
    const nodes = deviceNodes();
    const act = (iconName, label, fn) => h("button", { class: "qa", onclick: fn }, icon(iconName), label);
    add(page, 
      h("div", { class: "row", style: "gap:12px;padding:2px 2px 6px" }, h("div", { class: "ht " + sm.tone }),
        h("div", {}, h("b", { text: sm.title }), h("div", { class: "t3", style: "font-size:12px", text: (st.outbox_targets || []).length ? `${plural(st.outbox_targets.length, "clip", "clips")} waiting` : `Delivered ${st.stats.delivered} this session` }))),
      nodes.map(([n, i]) => deviceRow(n, i, { compact: true })),
      imageStrip(4),
      h("div", { style: "height:1px;background:var(--stroke);margin:6px 4px" }),
      act(st.paused ? "play" : "pause", st.paused ? "Resume sync" : "Pause all sync", (e) => pauseMenu(e.currentTarget)),
      act("send", "Send current clipboard to all", sendClipboard),
      act("folder", "Open screenshots folder", () => openFolder("screenshots")),
      h("div", { style: "height:1px;background:var(--stroke);margin:6px 4px" }),
      act("clip", "Open CopyClip", () => guard(() => api("POST", "/api/ui/open", { route: "overview" }))()),
      act("gear", "Settings", () => guard(() => api("POST", "/api/ui/open", { route: "settings" }))()),
      act("x", "Quit CopyClip", async () => { if (await confirmBox({ title: "Quit CopyClip?", body: "Clipboard sync stops until you start it again.", confirm: "Quit", danger: true })) guard(() => api("POST", "/api/quit", {}))(); }));
    return page;
  }

  // ------------------------------------------------------------------ routing
  const main = () => $("#main");
  function mount(node) {
    const m = main(), top = m.scrollTop;
    const isSettings = !!(node && node.classList && node.classList.contains("settings-shell-wrap"));
    // A fill page owns its scrolling, see .page.fill in app.css.
    m.classList.toggle("fill", !!(node && node.classList && node.classList.contains("fill")));
    m.classList.toggle("settings-shell", isSettings);
    fill(m, node);
    if (isSettings) { const s = m.querySelector(".settings-scroll"); if (s) s.scrollTop = 0; }
    else m.scrollTop = top;
  }
  function refreshScreen() {
    if (!S.screen) return;
    if (S.screen.update) S.screen.update(); else if (S.screen.build) mount(S.screen.build());
  }
  function buildNav() {
    const nav = $("#nav");
    const link = (id, label, ic) => h("a", { class: "ni", href: "#/" + id, "aria-current": S.route === id ? "page" : null, title: label,
      onclick: async (ev) => {
        if (S.route === "settings" && id !== "settings" && S.settingsDirty && S.settingsDirty()) {
          ev.preventDefault();
          if (await confirmBox({ title: "Discard unsaved settings?", body: "You have unsaved changes in Settings. Leaving now discards them.", confirm: "Discard and leave", danger: true })) {
            S.settingsDirty = () => false;
            location.hash = "#/" + id;
          }
        }
      } },
      icon(ic), h("span", { class: "lbl", text: label }),
      id === "activity" && S.status && waitingCount() ? h("span", { class: "badge", title: `${waitingCount()} clip(s) waiting for an offline device`, text: String(waitingCount()) }) : null);
    const sm = S.status ? summary() : null;
    const brand = h("div", { class: "brand" }, h("img", { src: "/icon.png", alt: "", width: "30", height: "30" }),
      h("div", {}, h("b", { text: "CopyClip" }), h("span", { text: S.status ? `Version ${S.status.version}` : "" })));
    fill(nav, brand, NAV.map(([id, l, ic]) => link(id, l, ic)), link("settings", "Settings", "gear"), h("div", { class: "sp" }),
      sm && h("div", { class: "ns" }, h("span", { class: "pl " + sm.tone, style: "align-self:flex-start", text: sm.label }),
        h("span", { style: "margin-top:6px", text: "Tray service running" }), h("span", { class: "t3", text: S.status.uptime_s ? `Up ${duration(S.status.uptime_s)}` : "" })));
  }
  async function loadConfig() { try { S.config = await api("GET", "/api/config"); } catch (e) { toast(e.message, "er"); } }
  function settingsRoute() { if (S.route === "settings") mount(settingsScreen()); }

  async function route() {
    closeMenu();
    const name = (location.hash.replace(/^#\/?/, "") || "overview").split("?")[0];
    const prevRoute = S.route;
    S.route = ["overview", "devices", "activity", "logs", "settings", "flyout"].includes(name) ? name : "overview";
    if (prevRoute === "settings" && S.route !== "settings") S.settingsDirty = () => false;
    if (prevRoute === "activity" && S.route === "overview" && S.actBefore !== null) S.events = [];
    document.body.classList.toggle("flyout", S.route === "flyout");
    document.title = S.route === "flyout" ? "CopyClip quick menu" : "CopyClip";
    buildNav();
    S.screen = {};
    if (["devices", "logs", "settings"].includes(S.route) && !S.config) await loadConfig();
    if (S.route === "settings") { await loadConfig(); }
    const builders = { overview: overviewScreen, devices: devicesScreen, activity: activityScreen, logs: logsScreen, settings: settingsScreen, flyout: flyoutScreen };
    S.screen.build = builders[S.route];
    S.eventsKey = ""; S.logsKey = "";
    const node = S.screen.build();   // may set S.screen.update (activity/logs)
    mount(node);
    main().scrollTop = 0;   // a new screen starts at the top, it must not inherit the previous screen's scroll offset
    if (S.screen.after) S.screen.after();
    if (S.route === "activity") pollActivity(true);
    if (S.route === "logs") pollLogs(true);
    if (S.route === "overview" || S.route === "flyout") pollActivity(true);
    const m = main();
    m.setAttribute("data-anim", "");
    clearTimeout(route.animTimer);
    route.animTimer = setTimeout(() => m.removeAttribute("data-anim"), 700);
    m.scrollTop = 0;
  }

  // ------------------------------------------------------------------ polling
  // If the tray this window belongs to is gone (restarted, quit, crashed), the window can never
  // reconnect: the next tray has a new port and key. Leaving it open would make "click the tray
  // icon" focus a dead window, so it closes itself after a grace period.
  const ORPHAN_AFTER_MS = 25000;
  let offlineSince = 0;
  function setConn(ok) {
    S.online = ok;
    // Wait a moment before showing it, so a slow first poll at startup does not flash a warning.
    clearTimeout(setConn.t);
    if (ok) $("#conn").hidden = true; else setConn.t = setTimeout(() => { if (!S.online) $("#conn").hidden = false; }, 1500);
    if (ok) { offlineSince = 0; return; }
    offlineSince = offlineSince || Date.now();
    if (Date.now() - offlineSince > ORPHAN_AFTER_MS) {
      document.body.replaceChildren(h("p", { style: "padding:32px;font-size:15px", text: "CopyClip was restarted or closed. This window is no longer connected, so it is closing." }));
      setTimeout(() => window.close(), 1200);
    }
  }
  let failures = 0;
  async function pollStatus(now = false) {
    try {
      const s = await api("GET", "/api/status");
      failures = 0; setConn(true);
      // A short ADB reconnect blip must not flip the whole app to "Degraded": a device that was up
      // within the last 20 s still counts as up. A real outage shows once the grace runs out.
      S.upAt = S.upAt || {};
      for (const [n, i] of Object.entries(s.nodes || {})) {
        if (i.available) S.upAt[n] = Date.now();
        else if (S.upAt[n] && Date.now() - S.upAt[n] < 20000) { i.available = true; i.grace = true; }
      }
      // Relative times ("12 s ago") only need a refresh on the screens that show them.
      const bucket = 0;
      const key = JSON.stringify(s, (k, v) => (k === "server_time" || k === "uptime_s" ? undefined : v)) + bucket;
      const changed = key !== S.statusKey;
      S.status = s; S.statusKey = key;
      migrateQuiet();
      if (s.nav) {   // the tray asked this window to show another screen
        if (S.navSeen !== undefined && s.nav.id !== S.navSeen && s.nav.route) location.hash = "#/" + s.nav.route;
        S.navSeen = s.nav.id;
      }
      if (changed) {
        buildNav();
        if (!S.screen || !S.screen.build) return;
        if (["overview", "flyout"].includes(S.route) || (S.route === "devices" && S.config)) mount(S.screen.build());
      }
    } catch (e) {
      failures += 1; if (failures >= 2) setConn(false);
    } finally {
      if (!now) setTimeout(pollStatus, document.hidden ? 5000 : 1500);
    }
  }
  async function pollActivity(force = false) {
    if (!["overview", "activity", "flyout"].includes(S.route)) return;
    const selection = () => JSON.stringify([S.route, S.actFilter, S.actQuery, S.actBefore]);
    const requested = selection();
    try {
      const q = new URLSearchParams({ limit: S.route === "activity" ? "200" : S.route === "flyout" ? "20" : "6" });
      if (S.route === "activity") {
        if (S.actFilter === "sensitive") q.set("kind", "sensitive");
        else if (["text", "image", "camera"].includes(S.actFilter)) q.set("kind", S.actFilter);
        else if (S.actFilter === "skipped") q.set("status", "skipped");
        if (S.actQuery) q.set("q", S.actQuery);
        if (S.actBefore !== null) q.set("before", String(S.actBefore));
      }
      const r = await api("GET", "/api/activity?" + q);
      if (requested !== selection()) return;
      S.actNextBefore = r.next_before ?? null;
      const key = JSON.stringify([S.actNextBefore, r.events.map((e) => [e.id, e.status, e.has_image, e.has_text, e.preview !== null])]);
      if (force || key !== S.eventsKey) {
        S.eventsKey = key; S.events = r.events; S.actTotal = r.total;
        if (S.route === "activity" && S.screen.update) S.screen.update();
        else if (S.route === "overview" && S.screen.build) mount(S.screen.build());
      }
    } catch (_) { /* status poll reports connectivity */ }
  }
  async function pollLogs(force = false) {
    if (S.route !== "logs") return;
    try {
      const q = new URLSearchParams({ level: S.logLevel, limit: "400" });
      if (S.logDevice) q.set("device", S.logDevice);
      if (S.logQuery) q.set("q", S.logQuery);
      const r = await api("GET", "/api/logs?" + q);
      const key = JSON.stringify([r.size, r.matched, r.total_lines]);
      if (force || key !== S.logsKey) { S.logsKey = key; S.logs = r; if (S.screen.update) S.screen.update(); }
    } catch (_) { /* ignore */ }
  }
  function applyTheme(v) {
    if (v === "system") document.documentElement.removeAttribute("data-theme"); else document.documentElement.setAttribute("data-theme", v);
    try { localStorage.setItem("cc_theme", v); } catch (_) { /* storage blocked */ }
  }

  // --------------------------------------------------------------------- boot
  // The Rust window stays out of sight until the first screen is drawn. It watches for this title, because the page has no other channel to it.
  function signalReady() {
    main().removeAttribute("data-anim");   // the first screen must be complete when it appears, not fading in
    let sent = false;
    const send = () => { if (!sent) { sent = true; document.title = "CopyClip ready"; } };
    requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(send, 100)));   // two frames drawn, then a moment to reach the screen
    setTimeout(send, 2000);   // for a window that never reports a frame
  }

  async function boot() {
    try { const t = localStorage.getItem("cc_theme"); if (t && t !== "system") applyTheme(t); } catch (_) { /* storage blocked */ }
    // The Rust build's own window adds host=tauri so the page can let the Windows 11 backdrop show through.
    if (new URLSearchParams(location.search).get("host") === "tauri") document.documentElement.dataset.host = "tauri";
    if (location.search.includes("t=")) history.replaceState(null, "", location.pathname + location.hash);  // drop the token from the address
    $("#app").hidden = false;
    window.addEventListener("hashchange", route);
    await pollStatus(true);
    if (!S.status) setConn(false);
    await route();
    if (document.documentElement.dataset.host === "tauri") signalReady();
    setTimeout(pollStatus, 1500);
    setInterval(() => { if (!document.hidden) { pollActivity(); pollLogs(); } }, 2000);
    const ping = () => api("POST", "/api/ping", {}).catch(() => {});
    ping(); setInterval(ping, 5000);
  }
  boot();
})();

"use strict";
/* The window only shows things and passes clicks on. The core (shirma_core::desk) makes all decisions.
   Document text is inserted only through textContent: markup from a document never runs. */

const tauri = window.__TAURI__;
const $ = id => document.getElementById(id);

async function send(name, args) {
  if (tauri) return tauri.core.invoke(name, args);
  const r = await fetch("/" + name, { method: "POST", headers: { "X-Token": location.hash.slice(1) }, body: JSON.stringify(args || {}) });
  const v = await r.json();
  if (!r.ok) throw v;
  return v;
}
const core = (command, args = {}) => send("call", { command, args });

function el(tag, props = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === "on") for (const [n, f] of Object.entries(v)) e.addEventListener(n, f);
    else if (k in e && k !== "list") e[k] = v;
    else e.setAttribute(k, v);
  }
  e.append(...children.filter(c => c !== null && c !== undefined));
  return e;
}
/* A button: disabled while it works, shows errors in words. */
function button(text, look, action) {
  const b = el("button", { type: "button", className: look, textContent: text });
  b.addEventListener("click", () => run(action, b));
  return b;
}
async function run(action, b) {
  if (b) b.disabled = true;
  try { await action(); } catch (e) { notice(typeof e === "string" ? e : String(e)); } finally { if (b) b.disabled = false; }
}
let screen = 0;
function show(step, ...children) {
  screen++;
  closeBubble();
  $("steps").replaceChildren(...T.steps.map((s, i) => {
    const li = el("li", { textContent: `${i + 1}. ${s}` });
    if (i === step) li.setAttribute("aria-current", "step");
    return li;
  }));
  $("screen").replaceChildren(...children);
  $("screen").scrollTop = 0;
  $("screen").focus();
}
function notice(text, ...buttons) {
  const last = document.activeElement;
  const close = () => { $("notice").hidden = true; if (last) last.focus(); };
  const all = buttons.length ? buttons.map(([t, look, f]) => button(t, look, async () => { close(); await f(); })) : [button(T.close, "big", close)];
  $("notice").replaceChildren(el("div", {}, el("p", { textContent: text }), el("div", { className: "row" }, ...all)));
  $("notice").hidden = false;
  all[0].focus();
}

// ---------------------------------------------------------------- start

async function home() {
  const { cases } = await core("home");
  const list = cases.map(c => el("li", {},
    el("span", { className: "name", textContent: c.title }),
    el("span", { className: "state", textContent: `${T.state[c.state]}, ${new Date(c.created * 1000).toLocaleDateString("ru")}` }),
    button(T.openCase, "plain", () => c.state === "review" ? review(c.id) : saved(c)),
    button(T.remove, "link", () => notice(T.removeAsk, [T.no, "big", () => {}], [T.removeYes, "plain", async () => { await core("delete", { id: c.id }); await home(); }])),
  ));
  show(0, el("div", { className: "page" },
    el("h1", { textContent: T.start }),
    el("div", { className: "two" },
      el("section", { className: "card" }, el("h2", { textContent: T.hideTitle }), el("p", { textContent: T.hideText }), button(T.hideButton, "big", () => pick(openDocument))),
      el("section", { className: "card" }, el("h2", { textContent: T.backTitle }), el("p", { textContent: T.backText }), button(T.backButton, "big", () => pick(openTranslation)))),
    el("p", { className: "soft" }, T.drop + " " + T.paste + " ", button(T.pasteLink, "link", () => paste())),
    list.length ? el("h2", { textContent: T.recent }) : null,
    el("ul", { className: "cases" }, ...list),
    el("p", { className: "foot", textContent: T.local }),
    el("div", { className: "row" }, el("span", { className: "soft", textContent: T.version(await send("version")) }), button(T.update, "plain", update))));
  dropped = openDocument;
}
async function update() {
  const found = await send("update_check");
  if (!found) return notice(T.newest);
  notice(T.updateFound(found.version, found.notes), [T.updateGo, "big", install], [T.later, "plain", () => {}]);
}
async function install() {
  const fill = el("i"), line = el("p", { "aria-live": "polite" });
  show(0, el("div", { className: "page" }, el("h1", { textContent: T.updating }), el("div", { className: "bar" }, fill), line, el("p", { className: "soft", textContent: T.updatingHelp })));
  dropped = null;
  const timer = setInterval(async () => { const n = await send("update_percent"); fill.style.width = `${n}%`; line.textContent = `${n}%`; }, 300);
  try { await send("update_install"); } catch (e) { await home(); throw e; } finally { clearInterval(timer); }
}
async function pick(then) {
  const path = await send("pick");
  if (path) await then(path);
}
let dropped = null;
async function openDocument(path) { await core("open", { path }); await progress(0, review); }
async function openTranslation(path, id) { await core("translated", { path, id }); await progress(3, spellings); }
function paste(id) {
  const area = el("textarea", { "aria-label": T.pasteTitle });
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.pasteTitle }), el("p", { textContent: T.pasteHelp }), area,
    el("div", { className: "row stick" }, button(T.pasteGo, "big", async () => { await core("pasted", { text: area.value, id }); await progress(3, spellings); }), button(T.back, "plain", home))));
  area.focus();
}

// ---------------------------------------------------------------- waiting

const clock = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
const roughly = s => s < 60 ? T.seconds(Math.ceil(s / 10) * 10) : T.minutes(Math.ceil(s / 60));

/* How far the work is and how long it will take: from the pages already read, before that from the last time. */
class Pace {
  constructor() { this.step = "";
    // Seconds per page on an ordinary laptop, until this computer has shown its own speed.
    this.known = { pages: 3, reading: 40 };
    try { Object.assign(this.known, JSON.parse(localStorage.getItem("pace"))); } catch { /* the first guess stays */ }
  }
  see(s, now = performance.now() / 1000) {
    if (s.step !== this.step) Object.assign(this, { step: s.step, page: s.page, start: now, turned: now, first: s.page });
    if (!s.pages) { this.start = this.turned = now; return { done: 0, left: null }; }
    if (s.page !== this.page) {
      Object.assign(this, { page: s.page, turned: now });
      this.known[s.step] = (now - this.start) / (s.page - this.first);
      try { localStorage.setItem("pace", JSON.stringify(this.known)); } catch { /* only the next first guess is lost */ }
    }
    const inPage = now - this.turned;
    const rate = this.known[s.step], rest = s.pages - s.page;
    // The bar always moves, ever slower, and never runs ahead of the page being read.
    const done = Math.min(s.pages, s.page + (rest ? 1 - Math.exp(-1.5 * inPage / rate) : 0)) / s.pages;
    // A page that takes longer than usual moves the estimate, so the time left never stands at zero.
    const page = rest ? Math.max(rate - inPage, 0.3 * inPage) : 0;
    const later = s.step === "pages" ? this.known.reading * s.pages : 0;
    return { done, left: page + Math.max(0, rest - 1) * rate + later };
  }
}

async function progress(step, then) {
  const title = el("h1"), line = el("p", { "aria-live": "polite" }), time = el("p", { className: "time" }), fill = el("i"), bar = el("div", { className: "bar wait" }, fill);
  show(step, el("div", { className: "page" }, title, bar, line, time, el("p", { className: "soft", textContent: T.long }), button(T.cancel, "plain", async () => { await core("cancel"); line.textContent = "…"; })));
  dropped = null;
  const mine = screen, began = performance.now(), pace = new Pace();
  while (mine === screen) {
    const s = await core("status");
    if (mine !== screen) return;
    if (s.state === "ready") return then(s.id);
    if (s.state === "idle") return home();
    if (s.state === "failed") { await home(); return notice(s.message); }
    if (title.textContent !== T[s.step]) title.textContent = T[s.step];
    const known = s.pages > 0;
    bar.classList.toggle("wait", !known);
    const { done, left } = pace.see(s);
    fill.style.width = known ? `${Math.max(3, 100 * done)}%` : "";
    time.textContent = `${T.passed(clock((performance.now() - began) / 1000))} · ${left === null ? T.counting : left < 5 ? T.almost : T.left(roughly(left))}`;
    const text = known ? T.page(Math.min(s.page + 1, s.pages), s.pages) : "";
    if (line.textContent !== text && line.textContent !== "…") line.textContent = text;
    await new Promise(r => setTimeout(r, 300));
  }
}

// ---------------------------------------------------------------- review

let leaks = new Set();
async function review(id) { leaks = new Set(); drawReview(await core("review", { id }), true); }

function drawReview(r, fresh) {
  const old = document.querySelector(".doc"), top = !fresh && old ? old.scrollTop : 0;
  const act = async (command, args = {}) => { closeBubble(); drawReview(await core(command, { id: r.id, ...args })); };
  const groups = new Map();
  const sheet = el("div", { className: "sheet" });
  for (const p of r.paragraphs) {
    const line = el("p", { className: [p.table && "table", p.unchecked && "unchecked", leaks.has(p.i) && "leak"].filter(Boolean).join(" ") });
    line.dataset.i = p.i;
    for (const x of p.pieces) {
      if (!x.kind) { line.append(x.text); continue; }
      const m = el("mark", { className: x.kind, textContent: x.text, tabIndex: 0, title: T.kinds[x.kind] });
      m.setAttribute("role", "button");
      const at = { paragraph: p.i, from: x.from };
      const open = e => { e.stopPropagation(); if (String(getSelection())) return; markBubble(m, x, at, act); };
      m.addEventListener("click", open);
      m.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(e); } });
      line.append(m);
      if (x.kind !== "Doubt") {
        if (!groups.has(x.kind)) groups.set(x.kind, new Map());
        const g = groups.get(x.kind), key = x.text.toLowerCase();
        if (!g.has(key)) g.set(key, { text: x.text, at });
      }
    }
    sheet.append(line);
  }
  sheet.addEventListener("mouseup", () => setTimeout(() => selectionBubble(act), 0));
  sheet.addEventListener("keyup", e => { if (e.shiftKey || e.key === "Shift") selectionBubble(act); });

  const side = el("div", { className: "scroll" });
  if (r.seen.length) side.append(el("div", { className: "box" }, el("h2", { textContent: T.seenTitle }), el("p", { textContent: T.seenHelp })));
  if (r.unchecked) side.append(el("div", { className: "box" }, el("h2", { textContent: T.uncheckedTitle }), el("p", { textContent: T.uncheckedHelp }), el("div", { className: "row" }, button(T.uncheckedShow, "plain", nextUnchecked), button(T.checked, "plain", () => act("checked")))));
  if (r.doubts) side.append(el("div", { className: "box" }, el("h2", { textContent: T.doubts(r.doubts) }), el("p", { textContent: T.doubtsHelp }), doubtWords(sheet), el("div", { className: "row" }, button(T.hideAll, "plain", () => act("hide_all")), button(T.keepAll, "plain", () => act("keep_all")), button(T.next, "link", nextDoubt))));
  side.append(el("h2", { textContent: groups.size ? T.list : T.nothing }));
  for (const kind of Object.keys(T.kinds)) {
    if (!groups.has(kind)) continue;
    const g = groups.get(kind);
    side.append(el("h3", { textContent: `${T.kinds[kind]}: ${g.size}` }), el("ul", {}, ...[...g.values()].map(x => el("li", {}, el("span", { textContent: x.text }), button(T.showIt, "link", () => act("show", x.at))))));
  }
  const save = button(T.save, "big", async () => {
    if (r.unchecked) return notice(T.uncheckedAsk, [T.uncheckedShow, "big", nextUnchecked]);
    if (r.doubts) {
      return askDoubts(T.doubtsAsk(r.doubts), r.id);
    }
    const s = await core("save", { id: r.id });
    if (s.leaks) {
      leaks = new Set(s.leaks);
      drawReview(await core("review", { id: r.id }));
      if (s.asked) return askDoubts(T.leaksAsk(s.asked), r.id);
      const first = document.querySelector(".leak");
      if (first) first.scrollIntoView({ block: "center" });
      if (!s.leaks.length) return notice(T.leaksHidden);
      return notice(T.leaks, [T.show, "big", () => document.querySelector("p.leak")?.scrollIntoView({ block: "center" })]);
    }
    await saved({ id: r.id, masked: s.path, from: s.lang });
  });
  const undo = button(T.undo, "plain", () => act("undo"));
  undo.disabled = !r.undo;
  const doc = el("div", { className: "doc" }, el("h1", { textContent: T.reviewTitle }), el("p", { textContent: T.reviewHelp }), sheet);
  if (fresh || !old) show(1, el("div", { className: "review" }, doc, el("aside", { className: "side" }, side, el("div", { className: "end" }, undo, save))));
  else $("screen").replaceChildren(el("div", { className: "review" }, doc, el("aside", { className: "side" }, side, el("div", { className: "end" }, undo, save))));
  doc.scrollTop = top;
  dropped = null;
}

/* Decide about all marked places at once and go on saving. */
function askDoubts(text, id) {
  const all = command => async () => { leaks = new Set(); drawReview(await core(command, { id })); document.querySelector(".end .big").click(); };
  notice(text, [T.show, "plain", nextDoubt], [T.hideAll, "big", all("hide_all")], [T.keepAll, "plain", all("keep_all")]);
  const list = doubtWords(document.querySelector(".sheet"));
  list.querySelectorAll("button").forEach(b => b.addEventListener("click", () => { $("notice").hidden = true; }));
  $("notice").querySelector("p").after(list);
}
/* The words in doubt in one list, so that a glance is enough. A click shows the place. */
function doubtWords(sheet) {
  const words = new Map();
  for (const m of sheet.querySelectorAll("mark.Doubt")) if (!words.has(m.textContent.toLowerCase())) words.set(m.textContent.toLowerCase(), m);
  return el("div", { className: "words" }, ...[...words.values()].map(m => button(m.textContent, "link", () => point(m))));
}
function point(m) {
  document.querySelectorAll(".now").forEach(x => x.classList.remove("now"));
  m.classList.add("now");
  m.scrollIntoView({ block: "center" });
}
let place = -1;
function nextUnchecked() {
  // Neighbouring paragraphs make one place.
  const all = [...document.querySelectorAll(".sheet p.unchecked")].filter(p => !(p.previousElementSibling && p.previousElementSibling.classList.contains("unchecked")));
  if (!all.length) return;
  place = (place + 1) % all.length;
  all[place].scrollIntoView({ block: "start" });
}
let doubt = -1;
function nextDoubt() {
  const all = [...document.querySelectorAll("mark.Doubt")];
  if (!all.length) return;
  doubt = (doubt + 1) % all.length;
  const m = all[doubt];
  point(m);
  setTimeout(() => m.click(), 60);
}

function bubble(rect, ...children) {
  const b = $("bubble");
  b.replaceChildren(...children);
  b.hidden = false;
  const w = b.offsetWidth, h = b.offsetHeight;
  b.style.left = Math.max(8, Math.min(rect.left, innerWidth - w - 8)) + "px";
  b.style.top = (rect.bottom + h + 12 < innerHeight ? rect.bottom + 8 : Math.max(8, rect.top - h - 8)) + "px";
}
function closeBubble() { $("bubble").hidden = true; }
function markBubble(m, x, at, act) {
  const buttons = x.kind === "Doubt"
    ? [button(T.hideIt, "big", () => act("hide", { ...at, to: at.from + x.text.length })), button(T.keepIt, "plain", () => act("keep", at))]
    : [button(T.showIt, "big", () => act("show", at))];
  bubble(m.getBoundingClientRect(), el("div", { className: "row" }, ...buttons), el("p", { textContent: T.everywhere }));
  $("bubble").querySelector("button").focus();
}
function selectionBubble(act) {
  const s = getSelection();
  if (!s.rangeCount || s.isCollapsed) return;
  const range = s.getRangeAt(0);
  const line = n => (n.nodeType === 1 ? n : n.parentElement).closest(".sheet p");
  const a = line(range.startContainer), b = line(range.endContainer);
  if (!a) return;
  const before = document.createRange();
  before.selectNodeContents(a);
  before.setEnd(range.startContainer, range.startOffset);
  const from = before.toString().length;
  // A double click at the end of a line grabs the start of the next one: take only the first line.
  const to = a === b ? from + range.toString().length : a.textContent.length;
  if (!a.textContent.slice(from, to).trim()) return;
  bubble(range.getBoundingClientRect(), el("div", { className: "row" }, button(T.hideIt, "big", async () => { s.removeAllRanges(); await act("hide", { paragraph: +a.dataset.i, from, to }); })), el("p", { textContent: T.everywhere }));
}
document.addEventListener("mousedown", e => { if (!$("bubble").contains(e.target)) closeBubble(); });
document.addEventListener("keydown", e => { if (e.key === "Escape") closeBubble(); });

// ---------------------------------------------------------------- ready to translate

async function saved(c) {
  let to = c.from === "it" || c.from === "en" ? "ru" : "it";
  const langs = Object.entries(T.langs).filter(([k]) => k !== c.from).map(([k, name]) => {
    const input = el("input", { type: "radio", name: "to", value: k, checked: k === to });
    input.addEventListener("change", () => { to = k; });
    return el("label", {}, input, name);
  });
  const copy = button(T.copy, "plain", async () => {
    await navigator.clipboard.writeText(await core("request", { to }));
    copy.textContent = T.copied + " ✓";
    setTimeout(() => { copy.textContent = T.copy; }, 2500);
  });
  show(2, el("div", { className: "page" },
    el("h1", { textContent: T.savedTitle }), el("p", { textContent: T.savedText }),
    el("div", { className: "path", textContent: c.masked }),
    el("div", { className: "row" }, button(T.showFile, "plain", () => send("reveal", { path: c.masked })), button(T.backToReview, "link", () => review(c.id))),
    el("ol", { className: "how", style: "margin-top:28px" },
      el("li", {}, T.how[0], el("div", { className: "langs" }, ...langs)),
      el("li", {}, T.how[1], el("div", { style: "margin-top:8px" }, copy)),
      el("li", {}, T.how[2]), el("li", {}, T.how[3])),
    el("div", { className: "row" }, button(T.haveTranslation, "big", () => pick(p => openTranslation(p, c.id))), button(T.pasteLink, "link", () => paste(c.id)))));
  dropped = p => openTranslation(p, c.id);
}

// ---------------------------------------------------------------- restore

async function spellings(id) { drawSpellings(await core("spellings", { id })); }
function drawSpellings(s) {
  const pending = new Set();
  const rows = s.rows.map(r => {
    const input = el("input", { value: r.text, "aria-label": `${T.inTranslation}: ${r.original}`, spellcheck: false });
    input.addEventListener("change", () => {
      const job = core("spell", { id: s.id, index: r.index, text: input.value }).then(next => {
        // The same surname in other rows has been corrected too.
        next.rows.forEach((n, i) => { if (inputs[i] !== document.activeElement) inputs[i].value = n.text; });
      });
      pending.add(job);
      run(() => job.finally(() => pending.delete(job)));
    });
    return [input, el("tr", {}, el("td", { textContent: r.original }), el("td", {}, input))];
  });
  const inputs = rows.map(r => r[0]);
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.spellTitle }), el("p", { textContent: rows.length ? T.spellHelp : T.noRows }),
    rows.length ? el("table", {}, el("thead", {}, el("tr", {}, el("th", { textContent: T.original }), el("th", { textContent: T.inTranslation }))), el("tbody", {}, ...rows.map(r => r[1]))) : null,
    el("div", { className: "row stick" }, button(T.finish, "big", async () => { await Promise.all(pending); done(await core("finish", { id: s.id })); }), button(T.back, "plain", home))));
  dropped = null;
}
function done(r) {
  const list = (title, help, items) => el("div", { className: "box" }, el("h2", { textContent: title }), el("p", { textContent: help }), el("ul", {}, ...items));
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.doneTitle }), el("p", { textContent: T.doneText }),
    el("div", { className: "path", textContent: r.path }),
    r.frame ? null : el("p", { className: "soft", textContent: T.notFrame }),
    r.missing.length ? list(T.missingTitle(r.missing.length), T.missingHelp, r.missing.map(m => el("li", {}, el("b", { textContent: m.text }), ` (${T.mockWas} «${m.mock}»). ${T.near}: «…${m.near}…»`))) : null,
    r.leftovers.length ? list(T.leftTitle, T.leftHelp, r.leftovers.map(w => el("li", { textContent: w }))) : null,
    el("div", { className: "row" }, button(T.openWord, "big", () => send("open_file", { path: r.path })), button(T.showFile, "plain", () => send("reveal", { path: r.path })), button(T.again, "link", home))));
}

// ----------------------------------------------------------------

$("home").addEventListener("click", () => run(home));
if (tauri) tauri.event.listen("tauri://drag-drop", e => {
  const path = e.payload.paths && e.payload.paths[0];
  if (path && dropped && $("notice").hidden) run(() => dropped(path));
});
run(home);

document.title = $("home").textContent = T.app;
$("steps").setAttribute("aria-label", T.stepsLabel);

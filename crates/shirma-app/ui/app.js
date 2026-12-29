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
  // A disabled button loses the keyboard focus: give it back afterwards.
  const held = b && document.activeElement === b;
  if (b) b.disabled = true;
  try { await action(); } catch (e) { notice(typeof e === "string" ? e : T.oops); } finally {
    if (b) b.disabled = false;
    if (held && b.isConnected && document.activeElement === document.body) b.focus({ preventScroll: true });
  }
}
let screen = 0;
function show(step, ...children) {
  screen++;
  closeBubble();
  $("home").replaceChildren(T.app, ...(atStart ? [] : [el("span", { textContent: T.toStart })]));
  $("steps").replaceChildren(...T.steps.map((s, i) => {
    const li = el("li", { textContent: `${i + 1}. ${s}` });
    if (i === step) li.setAttribute("aria-current", "step");
    return li;
  }));
  $("screen").replaceChildren(...children);
  $("screen").scrollTop = 0;
  $("screen").focus();
}
let lastFocus = null;
document.addEventListener("focusin", e => { if (!$("notice").contains(e.target)) lastFocus = e.target; });
function closeNotice() {
  $("notice").hidden = true;
  for (const id of ["top", "screen", "bubble"]) $(id).inert = false;
  const back = lastFocus && lastFocus.isConnected && !lastFocus.disabled && lastFocus.offsetParent ? lastFocus : $("screen");
  back.focus({ preventScroll: true });
}
function notice(text, ...buttons) {
  const all = buttons.length ? buttons.map(([t, look, f]) => button(t, look, async () => { closeNotice(); await f(); })) : [button(T.close, "big", closeNotice)];
  $("notice").replaceChildren(el("div", {}, el("p", { id: "says", textContent: text }), el("div", { className: "row" }, ...all)));
  $("notice").hidden = false;
  // Nothing behind the message can be pressed, not even from the keyboard.
  for (const id of ["top", "screen", "bubble"]) $(id).inert = true;
  (all.find(b => b.className === "big") || all[0]).focus();
}

// ---------------------------------------------------------------- start

let atStart = false;
async function home() {
  const mine = screen;
  const { cases } = await core("home");
  const list = cases.map(c => el("li", {},
    el("span", { className: "name", textContent: c.title }),
    el("span", { className: "state", textContent: `${T.state[c.masked ? c.state : "review"]}, ${new Date(c.created * 1000).toLocaleDateString("ru")}` }),
    button(T.openCase, "plain", () => c.masked ? saved(c) : review(c.id)),
    button(T.remove, "link", () => notice(T.removeAsk, [T.no, "big", () => {}], [T.removeYes, "plain", async () => {
      const r = await core("delete", { id: c.id });
      await home();
      if (r && r.message) notice(r.message);
    }])),
  ));
  const version = await send("version");
  // The person has already gone somewhere else.
  if (mine !== screen) return;
  atStart = true;
  show(0, el("div", { className: "page" },
    el("h1", { textContent: T.start }),
    el("div", { className: "two" },
      el("section", { className: "card" }, el("h2", { textContent: T.hideTitle }), el("p", { textContent: T.hideText }), button(T.hideButton, "big", () => pick(openDocument))),
      el("section", { className: "card" }, el("h2", { textContent: T.backTitle }), el("p", { textContent: T.backText }), button(T.backButton, "big", () => pick(openTranslation)))),
    el("p", { className: "soft" }, T.drop + " " + T.paste + " ", button(T.pasteLink, "link", () => paste())),
    list.length ? el("h2", { textContent: T.recent }) : null,
    el("ul", { className: "cases" }, ...list),
    el("p", { className: "foot", textContent: T.local }),
    el("div", { className: "row" }, el("span", { className: "soft", textContent: T.version(version) }), button(T.update, "plain", update))));
  dropped = openDocument;
  atStart = false;
}
async function update() {
  const found = await send("update_check");
  if (!found) return notice(T.newest);
  notice(T.updateFound(found.version, found.notes), [T.updateGo, "big", install], [T.later, "plain", () => {}]);
}
async function install() {
  const fill = el("i"), line = el("p", { "aria-live": "polite" });
  // The program closes by itself at the end: nothing else may be started meanwhile.
  $("home").disabled = true;
  show(0, el("div", { className: "page" }, el("h1", { textContent: T.updating }), el("div", { className: "bar" }, fill), line, el("p", { className: "soft", textContent: T.updatingHelp })));
  dropped = null;
  const timer = setInterval(async () => { const n = await send("update_percent"); fill.style.width = `${n}%`; line.textContent = `${n}%`; }, 300);
  try { await send("update_install"); } catch (e) { await home(); throw e; } finally { clearInterval(timer); $("home").disabled = false; }
}
async function pick(then) {
  const path = await send("pick");
  if (path) await then(path);
}
let dropped = null;
async function openDocument(path) { await core("open", { path }); await progress(0, review, home); }
/* `c` is the document the translation belongs to, when the person came from its screen. */
async function openTranslation(path, c) { await core("translated", { path, id: c && c.id }); await progress(3, spellings, c ? () => saved(c) : home); }
function paste(c) {
  const area = el("textarea", { "aria-label": T.pasteTitle, spellcheck: false, autocomplete: "off" });
  const back = c ? () => saved(c) : home;
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.pasteTitle }), el("p", { textContent: T.pasteHelp }), area,
    el("div", { className: "row stick" }, button(T.pasteGo, "big", async () => { await core("pasted", { text: area.value, id: c && c.id }); await progress(3, spellings, back); }), button(T.back, "plain", back))));
  dropped = p => openTranslation(p, c);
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

let stopping = false;
/* `back` is where the person returns after Cancel or a failure. */
async function progress(step, then, back) {
  stopping = false;
  // Reloading the window must not lose the work that still runs.
  try { sessionStorage.setItem("work", step); } catch { /* only a reload is affected */ }
  const title = el("h1"), line = el("p", { "aria-live": "polite" }), time = el("p", { className: "time" }), fill = el("i"), bar = el("div", { className: "bar wait" }, fill);
  const cancel = el("button", { type: "button", className: "plain", textContent: T.cancel });
  cancel.addEventListener("click", () => run(async () => { cancel.disabled = stopping = true; line.textContent = T.stopping; await core("cancel"); }));
  show(step, el("div", { className: "page" }, title, bar, line, time, el("p", { className: "soft", textContent: T.long }), cancel));
  dropped = null;
  const mine = screen, began = performance.now(), pace = new Pace();
  while (mine === screen) {
    const s = await core("status");
    if (mine !== screen) return;
    if (s.state === "ready") return then(s.id);
    if (s.state === "idle") return back();
    if (s.state === "failed") { await back(); return notice(s.message); }
    if (title.textContent !== T[s.step]) title.textContent = T[s.step];
    const known = s.pages > 0;
    bar.classList.toggle("wait", !known);
    const { done, left } = pace.see(s);
    fill.style.width = known ? `${Math.max(3, 100 * done)}%` : "";
    time.textContent = stopping ? "" : `${T.passed(clock((performance.now() - began) / 1000))} · ${left === null ? T.counting : left < 5 ? T.almost : T.left(roughly(left))}`;
    const text = known ? T.page(Math.min(s.page + 1, s.pages), s.pages) : "";
    if (!stopping && line.textContent !== text) line.textContent = text;
    await new Promise(r => setTimeout(r, 300));
  }
}

/* Work that goes on over the same screen: nothing can be pressed until it ends. `percent` tells how much is done. */
async function busy(text, work, percent) {
  const line = el("p", { className: "time" }), fill = el("i"), bar = el("div", { className: "bar wait" }, fill);
  const under = inert => { for (const id of ["top", "screen", "bubble"]) $(id).inert = inert; };
  $("busy").replaceChildren(el("div", {}, el("h2", { id: "doing", textContent: text }), bar, line));
  under(true);
  const began = performance.now();
  const tick = async () => {
    const passed = (performance.now() - began) / 1000, done = percent ? await percent().catch(() => 0) : 0;
    bar.classList.toggle("wait", !done);
    fill.style.width = done ? `${done}%` : "";
    // A guess from the first moments would jump about.
    const left = done > 5 && passed > 2 ? passed * (100 - done) / done : null;
    line.textContent = T.passed(clock(passed)) + (left === null ? "" : ` · ${left < 5 ? T.almost : T.left(roughly(left))}`);
  };
  // Short work ends before the eye notices it: a window that only flashes would alarm.
  const late = setTimeout(() => { $("busy").hidden = false; tick(); }, 250), timer = setInterval(tick, 300);
  try { return await work(); } finally {
    clearTimeout(late); clearInterval(timer);
    $("busy").hidden = true;
    under(false);
  }
}

// ---------------------------------------------------------------- review

let leaks = new Set();
let current = null;          // the review on the screen
let queue = Promise.resolve(); // decisions go to the core one after another
let steps = [];              // how many core edits each decision made, for Undo
async function review(id) {
  leaks = new Set(); steps = []; place = -1; handled = null;
  const mine = screen, r = await core("review", { id });
  if (mine === screen) drawReview(r, true);
}
/* A decision: one or more commands, one Undo. Nothing is drawn if the person has left the screen. */
function decide(...commands) {
  closeBubble();
  const mine = screen, id = current.id;
  const job = queue.then(async () => {
    const before = JSON.stringify(current.paragraphs);
    let made = 0, r = null, last = before;
    try {
      for (const [command, args] of commands) {
        r = await core(command, { id, ...args });
        const next = JSON.stringify(r.paragraphs);
        if (next !== last) made++;
        last = next;
      }
    } finally {
      if (made && commands[0][0] !== "undo") steps.push(made);
      if (r && mine === screen) {
        // A place where something was decided is no longer an open warning.
        const old = new Map(current.paragraphs.map(p => [p.i, JSON.stringify(p.pieces)]));
        for (const p of r.paragraphs) if (leaks.has(p.i) && old.get(p.i) !== JSON.stringify(p.pieces)) leaks.delete(p.i);
        drawReview(r);
      }
    }
  });
  queue = job.catch(() => {});
  return job;
}
function undo() {
  const n = steps.pop() || 1;
  return decide(...Array.from({ length: n }, () => ["undo"]));
}

function drawLine(p) {
  const line = el("p", { className: [p.table && "table", p.unchecked && "unchecked", leaks.has(p.i) && "leak"].filter(Boolean).join(" ") });
  line.dataset.i = p.i;
  for (const x of p.pieces) {
    if (!x.kind) { line.append(x.text); continue; }
    const m = el("mark", { className: x.kind, textContent: x.text, tabIndex: 0, title: T.kinds[x.kind] });
    m.setAttribute("role", "button");
    m.dataset.from = x.from;
    const at = { paragraph: p.i, from: x.from };
    const open = () => markBubble(m, x, at);
    m.addEventListener("click", () => { if (!String(getSelection())) open(); });
    m.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(); } });
    line.append(m);
  }
  return line;
}

function drawReview(r, fresh) {
  const drawn = fresh ? null : document.querySelector(".sheet");
  const focus = document.activeElement;
  const spot = !focus || focus === document.body || $("bubble").contains(focus) ? handled : null;
  const sideFocus = focus && focus.closest(".side") ? focus.dataset.key : null;
  const keep = drawn ? [document.querySelector(".side .scroll").scrollTop, document.querySelector(".side .words")?.scrollTop || 0] : [0, 0];
  current = r;

  // Only the changed paragraphs are drawn again: a long document stays smooth and does not jump.
  const sheet = drawn || el("div", { className: "sheet" });
  const seen = r.paragraphs.map(p => JSON.stringify([p, leaks.has(p.i)]));
  if (drawn && drawn.children.length === r.paragraphs.length) {
    const doc = document.querySelector(".doc"), top = doc.getBoundingClientRect().top;
    const scroller = doc.scrollHeight > doc.clientHeight + 1 ? doc : $("screen");
    const anchor = [...drawn.children].findIndex(p => p.getBoundingClientRect().bottom > top);
    const was = anchor < 0 ? 0 : drawn.children[anchor].getBoundingClientRect().top;
    [...drawn.children].forEach((p, n) => {
      if (p.shows === seen[n]) return;
      const line = drawLine(r.paragraphs[n]);
      line.shows = seen[n];
      // The height is known already; without it the lines above would shift the text.
      line.style.containIntrinsicSize = `auto ${p.offsetHeight}px`;
      p.replaceWith(line);
    });
    if (anchor >= 0) scroller.scrollTop += drawn.children[anchor].getBoundingClientRect().top - was;
  } else {
    sheet.replaceChildren(...r.paragraphs.map((p, n) => { const line = drawLine(p); line.shows = seen[n]; return line; }));
  }

  const groups = new Map();
  for (const p of r.paragraphs) for (const x of p.pieces) {
    if (!x.kind || x.kind === "Doubt") continue;
    if (!groups.has(x.kind)) groups.set(x.kind, new Map());
    const g = groups.get(x.kind), key = x.text.toLowerCase();
    if (!g.has(key)) g.set(key, { text: x.text, at: { paragraph: p.i, from: x.from } });
  }
  const side = el("div", { className: "scroll" });
  if (r.doubts) side.append(el("div", { className: "box" }, el("h2", { textContent: T.doubts(r.doubts) }), el("p", { textContent: T.doubtsHelp }), doubtWords(sheet), el("div", { className: "row" }, button(T.hideAll, "plain", () => decide(["hide_all"])), button(T.keepAll, "plain", () => decide(["keep_all"])), button(T.next, "link", nextDoubt))));
  if (r.unchecked) side.append(el("div", { className: "box" }, el("h2", { textContent: T.uncheckedTitle }), el("p", { textContent: T.uncheckedHelp }), el("div", { className: "row" }, button(T.uncheckedShow, "plain", nextUnchecked), button(T.checked, "plain", () => decide(["checked"])))));
  if (r.seen.length) side.append(el("div", { className: "box" }, el("h2", { textContent: T.seenTitle }), el("p", { textContent: T.seenHelp })));
  if (groups.size || !r.doubts) side.append(el("h2", { textContent: groups.size ? T.list : T.nothing }));
  for (const kind of Object.keys(T.kinds)) {
    if (!groups.has(kind)) continue;
    const g = groups.get(kind);
    side.append(el("h3", { textContent: `${T.kinds[kind]}: ${g.size}` }), el("ul", {}, ...[...g.values()].map(x => {
      const b = button(T.showIt, "link", () => decide(["show", x.at]));
      b.setAttribute("aria-label", `${T.showIt}: ${x.text}`);
      return el("li", {}, el("span", { textContent: x.text }), b);
    })));
  }
  const back = button(T.undo, "plain", undo);
  back.disabled = !r.undo;
  const end = el("div", { className: "end" }, back, button(T.save, "big", save));
  // Save comes before the document in the Tab order: hundreds of marked words would stand in the way.
  const aside = el("aside", { className: "side" }, end, side);
  [...aside.querySelectorAll("button")].forEach(b => { b.dataset.key = b.getAttribute("aria-label") || b.textContent; });
  if (drawn) document.querySelector(".side").replaceWith(aside);
  else show(1, el("div", { className: "review" }, aside, el("div", { className: "doc" }, el("h1", { textContent: T.reviewTitle }), el("p", { textContent: T.reviewHelp }), sheet)));
  [side.scrollTop] = keep;
  const words = side.querySelector(".words");
  if (words) words.scrollTop = keep[1];
  dropped = null;

  // The keyboard stays where the person was: on the same button or at the place just decided.
  if (!drawn || !$("notice").hidden) return;
  if (spot) (markAt(spot) || $("screen")).focus({ preventScroll: true });
  else if (sideFocus) ([...aside.querySelectorAll("button")].find(b => b.dataset.key === sideFocus && !b.disabled) || end.querySelector(".big")).focus({ preventScroll: true });
}
/* The mark at this place, or the next one after it. */
function markAt({ paragraph, from }) {
  const line = document.querySelector(`.sheet p[data-i="${paragraph}"]`);
  return line && [...line.querySelectorAll("mark")].find(m => +m.dataset.from >= from);
}

async function save() {
  const mine = screen;
  await queue;
  if (mine !== screen) return;
  const { id, unchecked, doubts } = current;
  if (unchecked) return notice(T.uncheckedAsk, [T.uncheckedShow, "big", nextUnchecked], [T.checked, "plain", async () => { await decide(["checked"]); await save(); }]);
  if (doubts) return askDoubts(T.doubtsAsk(doubts));
  const s = await busy(T.saving, () => core("save", { id }));
  if (mine !== screen) return;
  if (!s.leaks) return saved({ id, masked: s.path, from: s.lang });
  leaks = new Set(s.leaks);
  const r = await core("review", { id });
  if (mine !== screen) return;
  drawReview(r);
  if (s.asked) return askDoubts(T.leaksAsk(s.asked));
  if (!s.leaks.length) return notice(T.leaksHidden);
  const first = () => document.querySelector("p.leak")?.scrollIntoView({ block: "center" });
  first();
  notice(T.leaks, [T.show, "big", first]);
}

/* Decide about all marked places at once and go on saving. */
function askDoubts(text) {
  const all = command => async () => { leaks = new Set(); await decide([command]); await save(); };
  notice(text, [T.show, "plain", nextDoubt], [T.hideAll, "big", all("hide_all")], [T.keepAll, "plain", all("keep_all")]);
  const list = doubtWords(document.querySelector(".sheet"), closeNotice);
  $("notice").querySelector("p").after(list);
}
/* The words in doubt in one list, so that a glance is enough. A click shows the place. */
function doubtWords(sheet, first = () => {}) {
  const words = new Map();
  for (const m of sheet.querySelectorAll("mark.Doubt")) if (!words.has(m.textContent.toLowerCase())) words.set(m.textContent.toLowerCase(), m);
  return el("div", { className: "words" }, ...[...words.values()].map(m => button(m.textContent, "link", () => { first(); point(m); })));
}
/* Lines out of sight get their real height only when shown, so the first jump may miss: repeat it. */
async function reveal(e, block) {
  for (let n = 0; n < 3; n++) { e.scrollIntoView({ block }); await new Promise(r => setTimeout(r, 30)); }
}
async function point(m) {
  document.querySelectorAll(".now").forEach(x => x.classList.remove("now"));
  m.classList.add("now");
  getSelection().removeAllRanges();
  await reveal(m, "center");
  if (m.isConnected) m.click();
}
let place = -1;
async function nextUnchecked() {
  // Neighbouring paragraphs make one place.
  const all = [...document.querySelectorAll(".sheet p.unchecked")].filter(p => !(p.previousElementSibling && p.previousElementSibling.classList.contains("unchecked")));
  if (!all.length) return;
  place = (place + 1) % all.length;
  await reveal(all[place], "start");
}
let handled = null; // the place opened last
async function nextDoubt() {
  const all = [...document.querySelectorAll("mark.Doubt")];
  if (!all.length) return;
  const here = m => [+m.parentElement.dataset.i, +m.dataset.from];
  const after = m => { const [i, from] = here(m); return !handled || i > handled.paragraph || i === handled.paragraph && from > handled.from; };
  await point(all.find(after) || all[0]);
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
function markBubble(m, x, at) {
  handled = at;
  const buttons = x.kind === "Doubt"
    ? [button(T.hideIt, "big", () => decide(["hide", { ...at, to: at.from + x.text.length }])), button(T.keepIt, "plain", () => decide(["keep", at]))]
    : [button(T.showIt, "big", () => decide(["show", at]))];
  bubble(m.getBoundingClientRect(), el("div", { className: "row" }, ...buttons), el("p", { textContent: T.everywhere }));
  $("bubble").querySelector("button").focus();
}
/* The selected part of every paragraph the selection touches. */
function selected(range) {
  const parts = [];
  for (const p of document.querySelectorAll(".sheet p")) {
    if (!range.intersectsNode(p)) continue;
    const whole = document.createRange();
    whole.selectNodeContents(p);
    const before = whole.cloneRange(), text = p.textContent;
    let from = 0, to = text.length;
    if (whole.comparePoint(range.startContainer, range.startOffset) === 0) { before.setEnd(range.startContainer, range.startOffset); from = before.toString().length; }
    if (whole.comparePoint(range.endContainer, range.endOffset) === 0) { before.setStart(p, 0); before.setEnd(range.endContainer, range.endOffset); to = before.toString().length; }
    else if (whole.comparePoint(range.endContainer, range.endOffset) < 0) to = 0;
    if (text.slice(from, to).trim()) parts.push({ paragraph: +p.dataset.i, from, to });
  }
  return parts;
}
function selectionBubble() {
  const s = getSelection();
  if (!s.rangeCount || s.isCollapsed) return;
  const range = s.getRangeAt(0), parts = selected(range);
  if (!parts.length) return;
  bubble(range.getBoundingClientRect(), el("div", { className: "row" }, button(T.hideIt, "big", async () => { s.removeAllRanges(); handled = parts[0]; await decide(...parts.map(p => ["hide", p])); })), el("p", { textContent: T.everywhere }));
}
let selecting = false;
document.addEventListener("mousedown", e => {
  if (!$("bubble").contains(e.target)) closeBubble();
  selecting = !!e.target.closest(".doc");
});
// The button may be let go outside the page.
document.addEventListener("mouseup", () => { if (selecting) setTimeout(selectionBubble, 0); selecting = false; });
document.addEventListener("keyup", e => { if ((e.shiftKey || e.key === "Shift") && document.querySelector(".sheet") && $("notice").hidden) selectionBubble(); });
document.addEventListener("wheel", closeBubble, { passive: true });
document.addEventListener("keydown", e => {
  if (e.key !== "Escape") return;
  if (!$("notice").hidden) return closeNotice();
  if ($("bubble").hidden) return;
  closeBubble();
  if (handled) (markAt(handled) || $("screen")).focus({ preventScroll: true });
});

// ---------------------------------------------------------------- ready to translate

async function saved(c) {
  // The language of a document opened from the list is not known: then the person chooses.
  let to = !c.from ? null : c.from === "it" || c.from === "en" ? "ru" : "it";
  // Asked for in advance: the clipboard takes text only right after a click.
  const requests = {};
  const ask = lang => requests[lang] ||= core("request", { to: lang }).catch(e => { delete requests[lang]; throw e; });
  const langs = Object.entries(T.langs).filter(([k]) => k !== c.from).map(([k, name]) => {
    const input = el("input", { type: "radio", name: "to", value: k, checked: k === to });
    input.addEventListener("change", () => { to = k; ask(k).catch(() => {}); });
    return el("label", {}, input, name);
  });
  if (to) ask(to).catch(() => {});
  const copy = button(T.copy, "plain", async () => {
    if (!to) return notice(T.chooseLang);
    await copyText(await ask(to));
    copy.textContent = T.copied + " ✓";
    setTimeout(() => { copy.textContent = T.copy; }, 2500);
  });
  const file = action => async () => { try { await action(); } catch (e) { throw typeof e === "string" ? `${e} ${T.saveAgain}` : e; } };
  show(2, el("div", { className: "page" },
    el("h1", { textContent: T.savedTitle }),
    c.finished ? el("div", { className: "box" }, el("h2", { textContent: T.finishedBefore }), el("p", { className: "breaks", textContent: c.finished }), el("div", { className: "row" }, button(T.openWord, "plain", () => send("open_file", { path: c.finished })), button(T.showFile, "plain", () => send("reveal", { path: c.finished })))) : null,
    el("p", { textContent: T.savedText }),
    el("div", { className: "path", textContent: c.masked }),
    el("div", { className: "row" }, button(T.showFile, "plain", file(() => send("reveal", { path: c.masked }))), button(T.backToReview, "link", () => review(c.id))),
    el("ol", { className: "how", style: "margin-top:28px" },
      el("li", {}, T.how[0], el("div", { className: "langs" }, ...langs)),
      el("li", {}, T.how[1], el("div", { style: "margin-top:8px" }, copy)),
      el("li", {}, T.how[2]), el("li", {}, T.how[3])),
    el("div", { className: "row" }, button(T.haveTranslation, "big", () => pick(p => openTranslation(p, c))), button(T.pasteLink, "link", () => paste(c)))));
  dropped = p => openTranslation(p, c);
}

async function copyText(text) {
  try { return await navigator.clipboard.writeText(text); } catch { /* the older way below */ }
  const area = el("textarea", { value: text, className: "away", spellcheck: false, autocomplete: "off" }), focus = document.activeElement;
  document.body.append(area);
  area.select();
  const done = document.execCommand("copy");
  area.remove();
  if (focus) focus.focus();
  if (!done) throw T.notCopied;
}

// ---------------------------------------------------------------- restore

async function spellings(id) { drawSpellings(await core("spellings", { id })); }
function drawSpellings(s) {
  let last = Promise.resolve();
  const rows = s.rows.map(r => {
    const input = el("input", { value: r.text, "aria-label": `${T.inTranslation}: ${r.original}`, spellcheck: false, autocomplete: "off" });
    let stored = r.text;
    input.store = text => { stored = text; if (input !== document.activeElement) input.value = text; };
    input.addEventListener("change", () => {
      const text = input.value;
      if (!text.trim()) {
        // An empty field would silently keep the old spelling: show it again.
        input.value = stored;
        return notice(T.emptyField);
      }
      last = last.catch(() => {}).then(() => core("spell", { id: s.id, index: r.index, text }))
        // The same surname in other rows has been corrected too.
        .then(next => next.rows.forEach((n, i) => inputs[i].store(n.text)), e => { input.value = stored; throw e; });
      const job = last;
      run(() => job);
    });
    return [input, el("tr", {}, el("td", { textContent: r.original }), el("td", {}, input))];
  });
  const inputs = rows.map(r => r[0]);
  // A refused spelling is reported once, then the old one stands.
  const finishing = async () => { const job = last; last = Promise.resolve(); await job; };
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.spellTitle }), el("p", { textContent: rows.length ? T.spellHelp : T.noRows }),
    rows.length ? el("table", {}, el("thead", {}, el("tr", {}, el("th", { textContent: T.original }), el("th", { textContent: T.inTranslation }))), el("tbody", {}, ...rows.map(r => r[1]))) : null,
    el("div", { className: "row stick" }, button(T.finish, "big", async () => { await finishing(); const mine = screen, r = await busy(T.finishing, () => core("finish", { id: s.id }), () => core("finish_percent")); if (mine === screen) done(r); }), button(T.back, "plain", home))));
  dropped = null;
}
function done(r) {
  const list = (title, help, items) => el("div", { className: "box" }, el("h2", { textContent: title }), el("p", { textContent: help }), el("ul", {}, ...items));
  const place = m => el("li", {}, el("b", { textContent: m.text }), ` (${T.mockWas} «${m.mock}»). ${T.near}: «…${m.near}…»`);
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.doneTitle }), el("p", { textContent: T.doneText }),
    el("div", { className: "path", textContent: r.path }),
    r.frame ? null : el("p", { className: "soft", textContent: T.notFrame }),
    r.real.length ? list(T.realTitle(r.real.length), T.realHelp, r.real.map(place)) : null,
    r.missing.length ? list(T.missingTitle(r.missing.length), T.missingHelp, r.missing.map(place)) : null,
    r.guessed.length ? list(T.guessedTitle(r.guessed.length), T.guessedHelp, r.guessed.map(place)) : null,
    r.leftovers.length ? list(T.leftTitle, T.leftHelp, r.leftovers.map(w => el("li", { textContent: w }))) : null,
    el("div", { className: "row stick" }, button(T.openWord, "big", () => send("open_file", { path: r.path })), button(T.showFile, "plain", () => send("reveal", { path: r.path })), button(T.again, "link", home))));
  dropped = null;
}

// ----------------------------------------------------------------

async function start() {
  // The window may have been reloaded while the core was working.
  const s = await core("status");
  let step = 0;
  try { step = Number(sessionStorage.getItem("work")); } catch { /* a document, most likely */ }
  await (s.state === "working" ? progress(step, step ? spellings : review, home) : home());
}
$("home").addEventListener("click", () => run(async () => {
  const s = await core("status");
  if (s.state === "working" && !document.querySelector(".bar")) return start();
  // Leaving would hide the work, and the next document would be refused.
  if (s.state === "working" && !stopping) return notice(T.stopAsk, [T.goOn, "big", () => {}], [T.stopYes, "plain", () => { const b = document.querySelector(".page > button.plain"); if (b && document.querySelector(".bar")) b.click(); }]);
  if (s.state !== "working") await home();
}));
if (tauri) tauri.event.listen("tauri://drag-drop", e => {
  const paths = e.payload.paths || [];
  if (!paths.length || !$("notice").hidden || $("screen").inert) return;
  if (!dropped) return notice(T.notNow);
  if (paths.length > 1) return notice(T.oneFile);
  run(() => dropped(paths[0]));
});
document.title = T.app;
$("home").textContent = T.app;
$("steps").setAttribute("aria-label", T.stepsLabel);
run(start);

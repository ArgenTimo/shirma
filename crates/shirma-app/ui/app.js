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
let screen = 0, paging = null;
function show(step, ...children) {
  screen++;
  closeBubble();
  paging = null;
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
  asSent = table = null;
  const mine = screen;
  const { cases, last, full } = await core("home");
  const state = c => T.state[c.agreed ? "agreed" : ["reading", "compare", "returned", "rework"].includes(c.state) || c.masked ? c.state : "review"];
  const about = c => c.light ? T.light : c.state === "reading" && c.pages ? T.readPages(c.page, c.pages) : `${state(c)}, ${new Date(c.created * 1000).toLocaleDateString("ru")}`;
  const stage = c => c.agreed ? "agreed" : c.state;
  const list = cases.map(c => el("li", {},
    el("span", { className: "name", textContent: c.title }),
    el("span", { className: "state", textContent: about(c) }),
    c.light ? button(T.openDone, "plain", () => send("open_file", { path: c.finished })) : button(T.nextStep[stage(c)], "plain", () => goOn(c)),
    c.paper ? button(T.choiceWord, "link", () => word(c.id, c.state === "compare")) : null,
    button(T.remove, "link", () => notice(T.removeAsk, [T.no, "big", () => {}], [T.removeYes, "plain", async () => {
      const r = await core("delete", { id: c.id });
      await home();
      if (r && r.message) notice(r.message);
    }])),
  ));
  // Where the person stopped last time: one press brings them back there.
  const stopped = last && cases.find(c => c.id === last);
  const version = await send("version");
  // What is new is never worth an error message.
  const news = await core("news").catch(() => null), fresh = news && news.since ? newsAfter(news.since, version) : [];
  // The person has already gone somewhere else.
  if (mine !== screen) return;
  atStart = true;
  const panel = fresh.length ? el("section", { className: "news", "aria-labelledby": "news" }, el("h2", { id: "news", textContent: T.newsTitle }), points(fresh),
    button(T.newsRead, "plain", async () => { await core("news_read"); panel.remove(); $("screen").focus(); })) : null;
  show(0, el("div", { className: "page" },
    panel,
    stopped ? el("section", { className: "go" }, el("div", {}, el("h2", { textContent: T.goOnTitle }), el("p", { className: "name", textContent: stopped.title }), el("p", { className: "soft", textContent: T.goOnText[stage(stopped)] })), button(T.nextStep[stage(stopped)], "big", () => goOn(stopped))) : null,
    el("h1", { textContent: T.start }),
    el("section", { className: "card first" }, el("p", { textContent: T.hideText }), button(T.hideButton, stopped ? "plain" : "big", () => pick(openDocument)), el("p", { className: "soft", textContent: T.drop })),
    cases.some(c => c.masked && !c.light) ? el("p", { className: "soft" }, T.backHint + " " + T.paste + " ", button(T.pasteLink, "link", () => paste())) : null,
    list.length ? el("h2", { textContent: T.recent }) : null,
    el("ul", { className: "cases" }, ...list),
    full ? el("p", { textContent: T.full }) : null,
    el("p", { className: "foot", textContent: T.local }),
    el("div", { className: "row" }, el("span", { className: "soft", textContent: T.version(version) }), button(T.newsLink, "link", () => whatsNew(version)), button(T.update, "plain", update), button(T.settings, "plain", settings))));
  dropped = openDocument;
  atStart = false;
}
/* Points of the versions after `since`, the newest first. */
function newsAfter(since, version) {
  const order = v => v.split(".").reduce((sum, n) => sum * 1000 + +n, 0);
  return Object.keys(T.whatsNew).filter(v => order(v) > order(since) && order(v) <= order(version)).sort((a, b) => order(b) - order(a)).flatMap(v => T.whatsNew[v]);
}
const points = list => el("ul", {}, ...list.map(textContent => el("li", { textContent })));
function whatsNew(version) {
  show(0, el("div", { className: "page news-page" }, el("h1", { textContent: T.newsPage }), points(newsAfter("0.0.0", version)), button(T.back, "big", home)));
  dropped = null;
}
async function update() {
  const found = await send("update_check");
  if (!found) return notice(T.newest);
  notice(T.updateFound(found.version, found.notes), [T.updateGo, "big", install], [T.later, "plain", () => {}]);
}
/* Back to where the document stopped. */
async function goOn(c) {
  if (c.state === "reading") { await core("resume", { id: c.id }); return progress(0, review, home); }
  if (c.state === "returned") { await core("resume", { id: c.id }); return progress(3, returning, home); }
  return c.masked && c.state !== "rework" ? saved(c) : review(c.id);
}

const megabytes = n => Math.round(n / 1048576);
async function install() {
  const title = el("h1", { textContent: T.updating }), fill = el("i"), bar = el("div", { className: "bar" }, fill), line = el("p", { className: "time", "aria-live": "polite" }), time = el("p", { className: "time" }), help = el("p", { className: "soft", textContent: T.updatingHelp });
  const stop = button(T.updateStop, "plain", () => send("update_cancel"));
  // The program closes by itself at the end: nothing else may be started meanwhile.
  $("home").disabled = true;
  show(0, el("div", { className: "page" }, title, bar, line, time, help, stop));
  dropped = null;
  const began = performance.now();
  // What was here before this attempt says nothing about the speed.
  let first = null, last = 0, moved = began, installing = false;
  const timer = setInterval(async () => {
    const p = await send("update_progress").catch(() => null), now = performance.now();
    if (!p || installing) return;
    if (p.installing) {
      installing = true;
      title.textContent = T.installing;
      help.textContent = T.installingHelp;
      bar.classList.add("wait");
      fill.style.width = "";
      line.textContent = time.textContent = "";
      return stop.remove();
    }
    if (!p.all) return;
    if (p.done !== last) { last = p.done; moved = now; }
    if (first === null) first = { done: p.done, at: now };
    const n = Math.floor(100 * p.done / p.all), rate = (p.done - first.done) / (now - first.at);
    fill.style.width = `${n}%`;
    line.textContent = `${n}% · ${T.megabytes(megabytes(p.done), megabytes(p.all))}`;
    const left = rate > 0 && now - first.at > 2000 ? (p.all - p.done) / rate / 1000 : null;
    time.textContent = now - moved > 6000 ? T.updateWaiting : `${T.passed(clock((now - began) / 1000))} · ${left === null ? T.counting : left < 5 ? T.almost : T.left(roughly(left))}`;
  }, 300);
  const again = text => notice(text, [T.updateGoOn, "big", install], [T.later, "plain", () => {}]);
  try {
    // An answer means that the person has stopped it: at the end of an update the program closes.
    if (await send("update_install") === false) { await home(); again(T.updateStopped); }
  } catch (e) { await home(); again(typeof e === "string" ? e : T.oops); } finally { clearInterval(timer); $("home").disabled = false; }
}
async function settings() {
  let { speed } = await core("settings");
  const choice = Object.entries(T.speeds).map(([k, [name, text]]) => {
    const input = el("input", { type: "radio", name: "speed", value: k, checked: k === speed });
    input.addEventListener("change", () => run(async () => {
      try { ({ speed } = await core("set_speed", { speed: k })); } finally { document.querySelectorAll("[name=speed]").forEach(i => { i.checked = i.value === speed; }); }
    }));
    return el("label", {}, input, el("b", { textContent: name }), el("span", { textContent: text }));
  });
  show(0, el("div", { className: "page" }, el("h1", { id: "speed", textContent: T.settingsTitle }), el("p", { textContent: T.settingsHelp }),
    el("div", { className: "speeds", role: "radiogroup", "aria-labelledby": "speed" }, ...choice), button(T.back, "big", home)));
  dropped = null;
}
async function pick(then) {
  const path = await send("pick");
  if (path) await then(path);
}
let dropped = null;
/* A translation that is opened like a document goes to the document it was made of. */
async function openDocument(path, fresh) { await core("open", { path, new: fresh === true }); await progress(0, review, home); }
/* Only the person knows what this Word file is. */
function whichFile({ path, id }) {
  const name = path.split(/[\\/]/).pop(), hide = () => openDocument(path, true);
  if (id) return notice(T.maybeBack(name), [T.maybeBackYes, "big", () => openTranslation(path)], [T.maybeNew, "plain", hide], [T.cancelAsk, "link", () => {}]);
  notice(T.strangeFile(name), [T.maybeNew, "big", hide], [T.otherFile, "plain", () => pick(openDocument)], [T.cancelAsk, "link", () => {}]);
}
/* `c` is the document the translation belongs to, when the person came from its screen. */
async function openTranslation(path, c) { await core("translated", { path, id: c && c.id }); await progress(3, returning, c ? () => saved(c) : home); }
function paste(c) {
  const area = el("textarea", { "aria-label": T.pasteTitle, spellcheck: false, autocomplete: "off" });
  const back = c ? () => saved(c) : home;
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.pasteTitle }), el("p", { textContent: T.pasteHelp }), area,
    el("div", { className: "row stick" }, button(T.pasteGo, "big", async () => { await core("pasted", { text: area.value, id: c && c.id }); await progress(3, returning, back); }), button(T.back, "plain", back))));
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
  wait(now = performance.now() / 1000) {
    if (this.waited) { this.start += now - this.waited; this.turned += now - this.waited; }
    this.waited = now;
  }
  see(s, now = performance.now() / 1000) {
    if (!s.battery) this.waited = 0;
    if (s.step !== this.step) Object.assign(this, { step: s.step, page: s.page, start: now, turned: now, first: s.page });
    if (!s.pages) { this.start = this.turned = now; return { done: 0, left: null }; }
    if (s.page !== this.page) {
      const took = now - this.turned, before = this.page > this.first ? (this.turned - this.start) / (this.page - this.first) : took;
      // Pages kept from the last time fly by. The first one that is really read starts the count.
      const kept = s.step === "reading" && took < 1;
      if (kept) Object.assign(this, { start: now, first: s.page });
      else if (took > 5 * before) Object.assign(this, { start: this.turned, first: s.page - 1 });
      Object.assign(this, { page: s.page, turned: now });
      if (!kept) this.known[s.step] = (now - this.start) / (s.page - this.first);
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
  const cancel = el("button", { type: "button", id: "halt", className: "plain", textContent: T.cancel });
  cancel.addEventListener("click", () => run(async () => { cancel.disabled = stopping = true; line.textContent = T.stopping; await core("cancel"); }));
  const power = button(T.batteryGo, "plain", () => core("ignore_battery"));
  power.hidden = true;
  show(step, el("div", { className: "page" }, title, bar, line, time, el("p", { className: "soft", textContent: T.long }), el("div", { className: "row" }, power, cancel)));
  dropped = null;
  const mine = screen, began = performance.now(), pace = new Pace();
  while (mine === screen) {
    const s = await core("status");
    if (mine !== screen) return;
    if (s.state === "ready") return then(s.id);
    if (s.state === "returned") return returning(s.id);
    if (s.state === "unsure") { await back(); return whichFile(s); }
    if (s.state === "idle") return back();
    if (s.state === "failed") { await back(); return notice(s.message); }
    if (title.textContent !== T[s.step]) title.textContent = T[s.step];
    const known = s.pages > 0;
    bar.classList.toggle("wait", !known);
    const { done, left } = pace.see(s);
    fill.style.width = known ? `${Math.max(3, 100 * done)}%` : "";
    time.textContent = stopping ? "" : `${T.passed(clock((performance.now() - began) / 1000))} · ${left === null ? T.counting : left < 5 ? T.almost : T.left(roughly(left))}`;
    power.hidden = !s.battery || stopping;
    // Waiting for the charger says nothing about the speed.
    if (s.battery) { pace.wait(); if (!stopping) time.textContent = ""; }
    const text = s.battery ? T.battery : known ? T.page(Math.min(s.page + 1, s.pages), s.pages) : "";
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

// ---------------------------------------------------------------- comparing with the original

/* Pages of a PDF or a scan, side by side with the Word document made of them. The search begins after that. */
async function compare(id) {
  asSent = null;
  const mine = screen, c = await core("compare", { id });
  if (mine !== screen) return;
  const drawn = drawAll(c);
  // A document that cannot be drawn must not stand in the way: the search and the review work without the picture.
  if (!drawn) { await core("compare_agreed", { id }); return choice(id, c.own, true); }
  comparing = { id, c, drawn, chosen: [], many: false, zoom: comparing?.id === id ? comparing.zoom : 1 };
  await showPage(Math.min(Math.max(1, c.page), c.pages));
}
/* `before`: the same document as it was drawn last, so that only the changed sheets are laid out. */
function drawAll(c, before) {
  const under = el("div", { className: "under" });
  document.body.append(under);
  try { return Sheets.lay(c.parts, under, before, c.gone); } catch { return null; } finally { under.remove(); }
}
/* The sheets that hold a page of the original. As a rule there are as many sheets as pages. */
function sheetsOf({ c, drawn }, n) {
  if (drawn.sheets.length === c.pages) return [n - 1];
  const last = drawn.sheets.length - 1, sheet = i => Math.min(...drawn.where.get(key(c.lines[i])) || [Infinity]);
  const begin = k => Math.min(last, c.starts[k - 1] < c.lines.length ? sheet(c.starts[k - 1]) : last);
  const from = n === 1 ? 0 : begin(n), to = n === c.pages ? last : Math.max(from, begin(n + 1) - 1);
  return Array.from({ length: to - from + 1 }, (_, k) => from + k);
}
let comparing = null;
const key = line => line && `${line.part} ${line.n}`;
const ZOOMS = [1, 1.4, 2, 2.8];

async function showPage(n) {
  const s = comparing, { id } = s, mine = screen;
  if (n !== s.c.page) await core("compare_page", { id, page: n });
  if (mine !== screen) return;
  s.c.page = n;
  const { pages, seen } = s.c, good = () => new Set(s.c.good);
  const left = el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.yours }), right = el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.shapeKeys });
  const shot = el("div", { className: "shot" }), img = el("img", { alt: T.yours }), spot = el("i", { className: "spot", hidden: true });
  img.hidden = true;
  const waits = el("p", { className: "none", textContent: T.loadingPage, role: "status" });
  shot.append(waits, img, spot);
  left.append(shot);
  const go = (text, k) => { const b = button(text, "plain", () => showPage(k)); b.disabled = k < 1 || k > pages; return b; };
  const zoom = by => { const k = Math.min(Math.max(ZOOMS.indexOf(s.zoom) + by, 0), ZOOMS.length - 1); s.zoom = ZOOMS[k]; fit(); };
  const smaller = button(T.smaller, "plain", () => zoom(-1)), larger = button(T.larger, "plain", () => zoom(1));
  const notes = el("div", { className: "notes" }), tools = el("div", { className: "tools", role: "toolbar", "aria-label": T.inWord }), count = el("b", { className: "count", "aria-live": "polite" });
  const next = async () => {
    await core("compare_page", { id, page: n, good: true });
    s.c.good.push(n);
    if (here !== screen) return;
    await (n < pages ? showPage(n + 1) : begin());
  };
  const begin = async () => { await core("compare_agreed", { id }); if (here === screen) choice(id, s.c.own); };
  const rest = async () => {
    const unseen = pages - new Set([...good(), n]).size;
    if (!unseen) return begin();
    notice(T.restAsk(unseen), [T.restNo, "big", () => {}], [T.restYes, "plain", begin]);
  };
  const turn = by => async () => { await core("turn", { id, page: n, by }); await progress(0, review, () => review(id)); };
  const wrong = () => notice(T.wrongAsk, [T.wrongText, "big", () => fixPage(n)],
    ...seen.includes(n) && !s.c.own ? [[T.wrongTurn, "plain", () => notice(s.c.reshaped || s.c.other ? T.turnLoses : T.turnAsk, [T.turnRight, "plain", turn(1)], [T.turnOver, "plain", turn(2)], [T.turnLeft, "plain", turn(3)], [T.wrongBack, "plain", () => {}])]] : [],
    [T.wrongKeep, "plain", next], [T.wrongBack, "plain", () => {}]);
  const form = async to => {
    if (to === s.c.form) return;
    const { step } = await core("compare_form", { id, form: to });
    if (here === screen) await (step === "reading" ? progress(0, review, () => review(id)) : compare(id));
  };
  const language = async take => {
    const { step } = await core("compare_language", { id, take });
    if (here === screen) await (step === "reading" ? progress(0, review, () => review(id)) : compare(id));
  };
  const forms = el("div", { className: "forms", role: "radiogroup", "aria-label": T.formLabel }, ...Object.entries(T.forms).map(([k, [name, about, full]]) => {
    const b = el("button", { type: "button", role: "radio", "aria-checked": String(s.c.form === k), title: full }, el("b", { textContent: name }), el("span", { textContent: about }));
    b.addEventListener("click", () => run(() => form(k), b));
    return b;
  }));
  const yes = button(T.allGood, "big", next);
  show(1, el("div", { className: "compare" },
    el("div", { className: "bar-top" }, el("h1", { textContent: T.compareTitle, title: T.compareHelp }), forms,
      el("div", { className: "row" }, go(T.compareBack, n - 1), count, go(T.compareNext, n + 1), smaller, larger)),
    tools,
    el("section", { className: "side-one" }, el("h2", { textContent: T.yours }), left), el("section", { className: "side-two" }, el("h2", { textContent: T.inWord }), right),
    notes, el("div", { className: "row stick" }, yes, button(T.notGood, "plain", wrong), button(T.rework, "plain", () => rework(id)), pages > 1 ? button(T.allGoodRest, "plain", rest) : null)));
  dropped = null;
  const here = screen;
  let nums = [], pictures = new Set(), unclear = new Set();

  /* Both sheets are as wide as their windows, times the zoom, and stay at the same place. */
  const fit = () => {
    const share = v => { const h = v.scrollHeight - v.clientHeight, w = v.scrollWidth - v.clientWidth; return [h > 0 ? v.scrollTop / h : 0, w > 0 ? v.scrollLeft / w : 0]; }, was = share(right);
    smaller.disabled = s.zoom === ZOOMS[0];
    larger.disabled = s.zoom === ZOOMS.at(-1);
    shot.style.width = `${100 * s.zoom}%`;
    pictures = new Set();
    const boxes = nums.map(k => { const scale = Math.max(100, right.clientWidth - 2) * s.zoom / s.drawn.sheets[k].width, b = s.drawn.open(k, scale); b.scale = scale; b.sheet = s.drawn.sheets[k]; mark(b); return b; });
    right.replaceChildren(...boxes);
    for (const v of [left, right]) v.scrollTo((v.scrollWidth - v.clientWidth) * was[1], (v.scrollHeight - v.clientHeight) * was[0]);
    hand.ghosts();
    hand.frame();
  };
  const mark = box => {
    for (const p of box.querySelectorAll("p")) if (unclear.has(`${p.dataset.part} ${p.dataset.n}`) && p.textContent.trim()) { p.classList.add("doubtful"); p.title = T.shaky; }
    for (const i of box.pictures) {
      const name = `${i.dataset.part} ${i.dataset.link}`;
      if (i.dataset.gone === undefined) { pictures.add(name); i.classList.add("kept"); }
      (s.crops ??= new Map()).has(name) || s.crops.set(name, core("crop", { id, part: i.dataset.part, link: i.dataset.link }).catch(() => ""));
      s.crops.get(name).then(src => { if (src) i.src = src; });
    }
    // The same place of the original: the sheets are alike, so it is found by its position.
    if (nums.length > 1) return;
    const point = (e, scroll) => {
      const what = e.target.closest(".leaf p, .leaf img");
      spot.hidden = !what || what.tagName === "P" && !what.textContent.trim();
      if (spot.hidden) return;
      const b = box.getBoundingClientRect(), all = [...what.getClientRects()].filter(r => r.left < b.right && r.right > b.left), r = all[0];
      if (!r) return void (spot.hidden = true);
      const pad = .006;
      Object.assign(spot.style, { left: `${100 * ((r.left - b.left) / b.width - pad)}%`, top: `${100 * ((r.top - b.top) / b.height - pad)}%`, width: `${100 * (r.width / b.width + 2 * pad)}%`, height: `${100 * (r.height / b.height + 2 * pad)}%` });
      if (scroll) spot.scrollIntoView({ block: "nearest", inline: "nearest" });
    };
    box.addEventListener("mousemove", e => point(e, false));
    box.addEventListener("click", e => point(e, true));
    box.addEventListener("mouseleave", () => { spot.hidden = true; });
  };
  let leads = null, calm = 0;
  for (const [a, b] of [[left, right], [right, left]]) a.addEventListener("scroll", () => {
    if (leads && leads !== a) return;
    leads = a;
    clearTimeout(calm);
    calm = setTimeout(() => { leads = null; }, 120);
    b.scrollTop = a.scrollTop / Math.max(1, a.scrollHeight - a.clientHeight) * (b.scrollHeight - b.clientHeight);
    b.scrollLeft = a.scrollLeft / Math.max(1, a.scrollWidth - a.clientWidth) * (b.scrollWidth - b.clientWidth);
  });
  const hand = byHand(s, { n, right, tools, here, redraw: () => redraw() });
  /* Everything that the document says about this page, after each change anew. */
  const redraw = () => {
    const { c } = s, out = (c.stamps || []).map((x, k) => ({ ...x, k, line: c.written?.[k] })).filter(x => x.page === n), stamps = out.filter(x => x.kind === "stamp" && !["in", "own"].includes(x.line)), two = c.languages;
    // Small captions, and whatever later versions leave out: said quietly, shown when asked.
    const small = out.filter(x => !["stamp", "language"].includes(x.kind)), captions = small.filter(x => x.kind === "caption").length;
    const quiet = (text, shown) => { const b = button(text, "link", () => { s.small = !s.small; redraw(); }); b.setAttribute("aria-pressed", String(!!s.small)); return shown && el("p", { className: "calm" }, b); };
    const lines = Object.values(c.written || {}), without = lines.filter(x => x === "out").length;
    // Of an older document, or one whose line was deleted: it can still be written in by hand.
    const unplaced = stamps.filter(x => !x.line).length;
    nums = sheetsOf(s, n);
    unclear = new Set(c.lines.filter(l => c.unclear.some(([a, b]) => l.i >= a && l.i < b)).map(key));
    count.replaceChildren(T.comparePage(n, pages), ...good().has(n) ? [el("span", { textContent: `✓ ${T.pageGood}` })] : []);
    const say = text => el("p", { textContent: text });
    const told = () => notes.replaceChildren(...[
      hand.gone(),
      c.poor.includes(n) && say(T.poorPage), nums.length > 1 && say(T.manySheets(nums.length)),
      c.own && el("p", {}, `${T.reworkedPages} `, reworkBack(id)), pictures.size && say(T.keptPictures(pictures.size)),
      without + unplaced > 0 && el("p", { className: "calm" }, `${T.stampsLeft(without + unplaced)}${stamps.some(x => x.place) ? ` ${T.stampsWhere}` : ""}`,
        without ? button(T.stampsWrite, "plain", () => hand.stamps("stamps")) : null),
      lines.length > without && el("p", { className: "calm" }, T.stampsWritten(lines.length - without),
        button(T.stampsRemove, "plain", () => hand.stamps("no_stamps", lines.filter(x => x === "own").length))),
      quiet(T.captionsLeft(captions), captions), quiet(T.otherLeft(small.length - captions), small.length > captions),
      two && el("p", { className: "calm" }, two.taken ? T.twoTaken(T.twoTexts[two.taken]) : T.twoBoth,
        ...two.found.filter(x => x !== two.taken).map(x => button(T.twoTake(T.twoTexts[x]), "plain", () => language(x))),
        two.taken && button(T.twoKeep, "plain", () => language("both"))),
    ].filter(Boolean));
    for (const old of shot.querySelectorAll(".left-out")) old.remove();
    for (const { place, k, line, kind } of [...stamps, ...s.small ? small : []]) if (place) {
      const say = kind === "stamp" ? T.stampAdd : T.captionAdd, [x, y, x2, y2] = place, b = el("button", { type: "button", className: `left-out${kind === "stamp" ? "" : " mini"}`, title: say, "aria-label": say });
      Object.assign(b.style, { left: `${100 * x}%`, top: `${100 * y}%`, width: `${100 * (x2 - x)}%`, height: `${100 * (y2 - y)}%` });
      b.addEventListener("click", () => run(() => line === "out" ? hand.stamp(k) : hand.addAt((y + y2) / 2)));
      shot.append(b);
    }
    for (const { place, kind } of out) if (place && kind === "language") {
      const [x, y, x2, y2] = place, b = el("i", { className: "left-out other-text", title: T.twoWhere });
      Object.assign(b.style, { left: `${100 * x}%`, top: `${100 * y}%`, width: `${100 * (x2 - x)}%`, height: `${100 * (y2 - y)}%` });
      shot.append(b);
    }
    // Notes take room from the pages, so they come first.
    fit(); told(); fit();
  };
  redraw();
  let wide = right.clientWidth;
  const watch = new ResizeObserver(() => {
    if (here !== screen) return watch.disconnect();
    if (Math.abs(right.clientWidth - wide) > 1) { wide = right.clientWidth; fit(); }
  });
  watch.observe(right);
  yes.focus({ preventScroll: true });
  const src = await core("sheet", { id, page: n }).catch(() => null);
  if (here !== screen) return;
  // The place says that the page is on its way until it is really there, or that it cannot be shown.
  img.addEventListener("load", () => { waits.remove(); img.hidden = false; });
  img.addEventListener("error", () => { waits.textContent = T.noOriginal; });
  if (src) img.src = src; else waits.textContent = T.noOriginal;
}

/* What a removed thing is called, and what belongs to it. */
function goneName(g) {
  const [, name, kind] = /name="((\w+(?: and \w+)?) \d+)/.exec(g.xml.slice(0, 4000)) || [], words = [...g.xml.matchAll(/<w:t(?: [^>]*)?>([^<]*)</g)].map(m => m[1]).join("").trim();
  const plain = new DOMParser().parseFromString(words, "text/html").documentElement.textContent;
  if (g.kind === "d") return { key: kind === "Stamp" ? `${g.part} ${name}` : null, text: T.goneKinds[kind] || T.goneKinds.Picture };
  return { key: null, text: g.kind === "p" && plain ? `«${plain.length > 24 ? `${plain.slice(0, 22)}…` : plain}»` : T.goneKinds[g.kind] };
}

const KINDS = { p: "n", t: "t", r: "r", d: "d" };
const sameThing = (a, b) => a.part === b.part && a.kind === b.kind && a.n === b.n;
/* `s.later`: after the search. There a click on a mark and a selection of words decide what is hidden, and `s.later`
   takes the new state of the document.
   Correcting on the page itself. What is chosen is only a number in the Word file: the core changes the file and the
   page is drawn anew from it. */
function byHand(s, { n, right, tools, here, redraw }) {
  const { id } = s, last = { p: null, word: null };
  let writing = null, working = false;
  let removed = [];
  const item = (e, kind) => ({ part: e.dataset.part, kind, n: +e.dataset[KINDS[kind]] });
  const all = x => [...right.querySelectorAll(`[data-${KINDS[x.kind]}="${x.n}"]`)].filter(e => e.dataset.part === x.part && !(x.kind !== "p" && e.tagName === "P"));
  /* The thing as it is seen: the same text may be drawn for two sheets, and one of them is hidden. */
  const place = x => {
    for (const e of all(x)) {
      const b = e.closest(".leaves").getBoundingClientRect(), r = [...e.getClientRects()].find(r => r.right > b.left + 1 && r.left < b.right - 1 && r.bottom > b.top && r.top < b.bottom);
      if (r) return { e, r, box: e.closest(".leaves"), b };
    }
    return null;
  };
  const loose = x => { const e = all(x)[0]; return !!e && (x.kind === "d" || x.kind === "t") && e.style.position === "absolute"; };
  /* A stamp that could not be parted from what it covers: there may be words that nobody has read. */
  const melted = x => x.kind === "d" && all(x).some(e => /^Stamp and signature/.test(e.dataset.name));
  const line = x => x.kind === "p" ? s.c.lines.find(l => l.part === x.part && l.n === x.n) : null;
  const words = x => {
    if (x.kind === "p") return x;
    if (x.kind !== "d") return null;
    const inside = all(x)[0]?.querySelectorAll("p") || [], p = [...inside].find(p => last.p && sameThing(item(p, "p"), last.p)) || [...inside].find(p => p.textContent.trim());
    return p ? item(p, "p") : null;
  };
  const frame = () => {
    for (const e of right.querySelectorAll(".chosen")) e.classList.remove("chosen");
    for (const x of s.chosen) for (const e of all(x)) e.classList.add("chosen");
    draw();
  };
  const choose = list => { s.chosen = list; frame(); };
  const draw = () => {
    const x = s.chosen[0], single = s.chosen.length === 1 ? x : null, cell = single?.kind === "p" && all(single)[0]?.closest("tr"), held = tools.contains(document.activeElement) || document.activeElement === document.body ? pushed : "";
    const text = single && words(single), written = text && line(text)?.text.trim();
    const many = el("button", { type: "button", className: "plain", textContent: T.shapeMany, "aria-pressed": String(s.many) });
    many.addEventListener("click", () => { s.many = !s.many; draw(); });
    const undo = button(T.shapeUndo, "plain", () => s.core ? backUndo() : s.later ? decide("undo") : step("compare_undo")), redo = button(T.shapeRedo, "plain", () => step("compare_redo"));
    undo.disabled = !s.c.undo && !(s.core && (table?.r.can_undo || table?.typed));
    redo.disabled = !s.c.redo;
    const top = tools.children.length ? right.getBoundingClientRect().top : null, was = right.scrollTop;
    tools.style.minHeight = "";
    tools.replaceChildren(el("div", { className: "row" }, ...x ? [
      single ? null : el("b", { textContent: T.shapeChosen(s.chosen.length) }),
      written ? button(T.fix, "plain", () => write(text)) : null, ...firm() ? [] : [button(T.shapeDelete, "plain", remove), button(T.shapeUp, "plain", () => shift(-1)), button(T.shapeDown, "plain", () => shift(1)),
      single ? button(T.shapeAdd, "plain", () => add(single)) : null,
      cell ? button(T.shapeRow, "plain", () => choose([item(cell, "r")])) : null,
      single && (cell || single.kind === "r") ? button(T.shapeTable, "plain", () => choose([item(all(single)[0].closest("table"), "t")])) : null, many],
    ].filter(Boolean) : [el("span", { className: "soft", textContent: firm() ? T.backFirmHelp : s.core ? T.backPageHelp : asSent ? T.sentHelp : s.later ? T.hideHint : T.shapeHint })]), el("div", { className: "row" }, undo, s.later ? null : redo), ...s.chosen.some(melted) ? [el("p", { className: "under-stamp", textContent: T.underStamp })] : []);
    if (top !== null) stay(right.getBoundingClientRect().top - top, was);
    if (held) [...tools.querySelectorAll("button:enabled")].find(b => b.textContent === held)?.focus({ preventScroll: true });
    if (document.activeElement === document.body) right.focus({ preventScroll: true });
  };
  /* The bar may have become higher or lower. The page stays where it is under the pointer: the next press, or the second
     one of a double click, must not fall on something else. */
  const stay = (by, was) => {
    if (Math.abs(by) < 1) return;
    // `was` is read before the change: a higher view may have scrolled back by itself.
    const to = was + by, room = right.scrollHeight - (parseFloat(right.style.getPropertyValue("--more")) || 0) - right.clientHeight;
    right.style.setProperty("--more", `${Math.max(0, Math.ceil(to - room))}px`);
    right.scrollTop = to;
    // At the top of the page there is nothing to scroll back: the bar keeps its height.
    if (to < 0) tools.style.minHeight = `${tools.offsetHeight - to}px`;
  };
  // A button of the bar is drawn anew after its work, and the keyboard stays on it.
  let pushed = "";
  tools.addEventListener("click", e => { pushed = e.target.closest("button")?.textContent || ""; }, true);

  /* The answer of the core is the whole document as it is now. */
  const take = async c => {
    if (here !== screen) return;
    if (s.later) return s.later(c);
    const drawn = drawAll(c, s.drawn);
    if (!drawn) return compare(id);
    s.chosen = c.items || [];
    const page = c.page;
    Object.assign(s, { c, drawn });
    if (page !== n) return showPage(page);
    redraw();
    if (s.chosen.length && !place(s.chosen[0])) {
      // It has gone over the border of the page, and the person goes along.
      const x = s.chosen[0], i = x.kind === "p" && line(x)?.i, to = i === false || i === undefined ? n : c.starts.findLastIndex(b => b <= i) + 1;
      if (to >= 1 && to !== n) return showPage(to);
    }
    if (s.chosen.length) place(s.chosen[0])?.e.scrollIntoView({ block: "nearest" });
  };
  const alone = async f => {
    if (working || writing) return;
    working = true;
    // Decisions about the marks and changes of the text come one after another.
    const job = queue.then(f);
    queue = job.catch(() => {});
    try { await job; } finally { working = false; }
  };
  /* The finished pages of a hard paper: its boxes belong to the original, and only the words of the translation are put
     right here. */
  const firm = () => !!s.c.firm;
  const change = (act, items, more = {}) => firm() ? notice(T.backFirm) : alone(async () => take(await core(s.core?.change || "compare_change", { id, state: s.c.state, act, items, ...more })));
  const back = ids => change("back", [], { ids });
  /* Lines for the stamps of the original, all of them or one. A line with the words of the person is not lost silently. */
  const stamps = async (act, own) => {
    if (own) return notice(T.stampsOwn(own), [T.stampsOwnNo, "big", () => change(act, [])], [T.stampsOwnYes, "plain", () => change(act, [], { all: true })], [T.wrongBack, "plain", () => {}]);
    await change(act, []);
    if (here === screen) choose([]);
  };
  const stamp = async k => {
    await change("stamps", [], { stamp: k });
    if (here !== screen || !s.chosen.length) return;
    place(s.chosen[0])?.e.scrollIntoView({ block: "center" });
    write(s.chosen[0]);
  };
  const step = command => alone(async () => take(await core(command, { id })));
  const remove = async () => {
    if (firm()) return notice(T.backFirm);
    await change("delete", s.chosen);
    if (here === screen) { choose([]); right.focus({ preventScroll: true }); }
  };
  const shift = by => s.chosen.every(loose) ? change("move", s.chosen, { dx: 0, dy: 10 * by }) : change(by < 0 ? "up" : "down", s.chosen);

  /* What was removed from this page: a pale outline at its place with a button that brings it back. */
  const ghosts = () => {
    for (const b of right.querySelectorAll(".give")) b.remove();
    const view = right.getBoundingClientRect(), groups = new Map();
    for (const e of right.querySelectorAll("[data-gone]")) {
      if (e.parentElement.closest("[data-gone]")) continue;
      const b = e.closest(".leaves").getBoundingClientRect(), r = e.getBoundingClientRect(), g = s.c.gone.find(g => g.id === +e.dataset.gone);
      if (!g || r.left > b.right - 2 || r.right < b.left + 2 || r.top > b.bottom || r.bottom < b.top) continue;
      // A stamp and the words on it went together and come back together.
      const name = goneName(g), key = name.key || g.id, had = groups.get(key);
      if (had) { had.ids.add(g.id); continue; }
      groups.set(key, { ids: new Set([g.id]), text: name.text, r, edge: b.right, strip: e.classList.contains("strip") });
    }
    removed = [...groups.values()];
    const taken = [];
    for (const g of removed) {
      const b = button(T.goneBack, "give", () => back([...g.ids]));
      b.title = b.ariaLabel = T.goneBackThis(g.text);
      right.append(b);
      const w = b.offsetWidth, h = b.offsetHeight;
      // Beside a line the margin is free; on a larger thing there may be words, so the button waits for the pointer.
      b.classList.toggle("far", !g.strip);
      b.near = g.r;
      let x = (g.strip ? Math.max(g.r.right - w, g.edge - w - 6) : (g.r.left + g.r.right - w) / 2) - view.left + right.scrollLeft, y = (g.strip ? g.r.top - h / 2 : (g.r.top + g.r.bottom - h) / 2) - view.top + right.scrollTop;
      x = Math.max(2, Math.min(x, right.scrollWidth - w - 2));
      // Several things may have stood at one place.
      while (taken.some(t => Math.abs(t.x - x) < w && Math.abs(t.y - y) < h)) y += h + 2;
      taken.push({ x, y });
      Object.assign(b.style, { left: `${x}px`, top: `${Math.max(2, y)}px` });
    }
  };
  right.addEventListener("pointermove", e => {
    const at = r => e.clientX > r.left - 14 && e.clientX < r.right + 14 && e.clientY > r.top - 14 && e.clientY < r.bottom + 14;
    for (const b of right.querySelectorAll(".give.far")) b.classList.toggle("close", at(b.getBoundingClientRect()) || at(b.near));
  });
  /* The same as a list. */
  const gone = () => {
    if (!removed.length) return null;
    const few = removed.slice(0, 5);
    return el("p", { className: "calm removed" }, T.goneList, ...few.map(g => { const b = button(g.text, "plain", () => back([...g.ids])); b.title = b.ariaLabel = T.goneBackThis(g.text); return b; }),
      removed.length > 1 ? button(T.goneAll(removed.length), "link", () => back(removed.flatMap(g => [...g.ids]))) : null);
  };

  /* A field over the page: the words of a line, or a new text under it. */
  const field = (x, value, name, [done, drop], store) => {
    const at = place(x), view = right.getBoundingClientRect();
    if (!at) return;
    const area = el("textarea", { value, "aria-label": name, placeholder: value ? "" : name, spellcheck: false, autocomplete: "off" });
    const high = () => { area.style.height = "auto"; area.style.height = `${area.scrollHeight + 4}px`; };
    const close = () => { box.remove(); writing = s.store = null; right.focus({ preventScroll: true }); };
    const save = async () => { const text = area.value; close(); await store(text); };
    s.store = save;
    const box = el("div", { className: "over" }, area, el("div", { className: "row" }, button(done, "big", save), button(drop, "plain", close)));
    const width = Math.min(Math.max(at.r.width + 24, 340), right.clientWidth - 16), x0 = Math.min(Math.max(at.r.left - view.left - 12, 8), right.clientWidth - width - 8);
    Object.assign(box.style, { width: `${width}px`, left: `${x0 + right.scrollLeft}px`, top: `${(value ? at.r.top - 10 : at.r.bottom + 4) - view.top + right.scrollTop}px` });
    area.addEventListener("input", high);
    area.addEventListener("keydown", e => {
      e.stopPropagation();
      if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); run(save); }
      if (e.key === "Escape") close();
    });
    writing = box;
    right.append(box);
    high();
    area.focus({ preventScroll: true });
    box.scrollIntoView({ block: "nearest" });
  };
  const write = x => {
    const l = line(x);
    if (!l || l.fixed) return notice(firm() ? T.backFirmLine : T.shapeFixed);
    // The words of the translation behind the line of the finished file.
    const { i, text: was } = l.own || l;
    field(x, was, T.fix, [T.fixSave, T.fixCancel], async text => {
      if (text === was) return;
      if (!text.trim()) return change("delete", [x]);
      await alone(async () => { const c = await core(s.core?.edit || "edit", { id, paragraph: i, text }); await take({ ...c, items: [x] }); });
    });
  };
  const add = x => field(x, "", T.shapeNew, [T.shapeAddDone, T.shapeAddCancel], async text => {
    if (!text.trim()) return;
    const at = place(x), k = at?.box.scale;
    await change("add", [x], loose(x) && at ? { text, x: (at.r.left - at.b.left) / k, y: (at.r.bottom - at.b.top) / k + 4, width: Math.max(120, at.r.width / k) } : { text });
  });
  /* Beside a stamp of the original that is not in the document: after the line at the same height. */
  const addAt = share => {
    const box = right.querySelector(".leaves");
    if (!box || writing) return;
    const b = box.getBoundingClientRect(), y = b.top + b.height * share;
    const lines = [...box.querySelectorAll("p")].filter(p => p.textContent.trim() && !p.closest("table") && p.dataset.part === "word/document.xml").map(p => [p, place(item(p, "p"))]).filter(([, at]) => at);
    const near = lines.filter(([, at]) => at.r.bottom <= y).at(-1) || lines[0];
    if (!near) return;
    choose([item(near[0], "p")]);
    near[1].e.scrollIntoView({ block: "nearest" });
    add(s.chosen[0]);
  };

  // ---- the mouse
  /* Everything under the pointer, the smallest thing first. A line counts as large as its words. Where it has none, the
     picture there is meant; the frame around the page comes last. */
  /* A translation may come back without the names. There something as large as the page is taken for a frame. */
  const isFrame = b => {
    if (!/^Object/.test(b.dataset.name)) return /^Frame/.test(b.dataset.name);
    const r = b.getBoundingClientRect(), page = b.closest(".leaves")?.getBoundingClientRect();
    return !!page && r.width > .6 * page.width && r.height > .4 * page.height;
  };
  // A line is too thin to be hit exactly.
  const isThin = r => Math.min(r.width, r.height) < 8;
  const under = e => {
    if (e.target.closest(".over, .give")) return [];
    const list = [], size = r => r.width * r.height;
    const add = (x, area) => { if (!list.some(y => sameThing(x, y))) list.push(Object.assign(x, { area })); };
    last.p = last.word = null;
    for (const t of document.elementsFromPoint(e.clientX, e.clientY)) {
      if (!right.contains(t) || t.closest("[data-gone]")) continue;
      const leaves = t.closest(".leaves"), sheet = leaves && size(leaves.getBoundingClientRect()), box = t.closest("[data-d]");
      if (!sheet) continue;
      const p = t.matches("p") ? t : t.matches("td") ? t.querySelector("p") : t.closest("p");
      if (p && p.dataset.n !== undefined) {
        const word = [...p.querySelectorAll("span")].find(w => [...w.getClientRects()].some(r => r.left <= e.clientX && e.clientX <= r.right && r.top <= e.clientY && e.clientY <= r.bottom));
        last.p ??= item(p, "p");
        if (word) last.word ??= item(p, "p");
        // A text box is one thing; pressed once more it lets its lines be chosen.
        const own = p.closest("[data-d]");
        if (own && own.querySelectorAll("p").length < 2) add(item(own, "d"), size(own.getBoundingClientRect()));
        else if (own) { const area = size(own.getBoundingClientRect()); add(item(own, "d"), area); add(item(p, "p"), area + 1); }
        else add(item(p, "p"), word ? [...p.querySelectorAll("span")].reduce((sum, w) => sum + size(w.getBoundingClientRect()), 0) : .45 * sheet);
      }
      if (box && !isFrame(box) && !isThin(box.getBoundingClientRect())) add(item(box, "d"), size(box.getBoundingClientRect()));
      const table = t.closest("table[data-t]");
      if (table) add(item(table, "t"), Math.max(size(table.getBoundingClientRect()), .46 * sheet));
    }
    // A frame is its line: it is chosen there and never from inside, where everything else is.
    const on = (r, d) => e.clientX > r.left - d && e.clientX < r.right + d && e.clientY > r.top - d && e.clientY < r.bottom + d;
    const words = e.target.closest("span"), over = Math.min(...list.filter(x => x.kind === "d").map(x => x.area));
    for (const b of right.querySelectorAll("[data-d]")) {
      const q = b.getBoundingClientRect();
      // What lies over a line, like a signature, comes before it.
      if (isThin(q) && q.width && !b.closest("[data-gone]") && on(q, 5)) { add(item(b, "d"), words ? Infinity : over < Infinity ? over + 1 : 0); continue; }
      if (isFrame(b) && !b.closest("[data-gone]") && on(q, 6) && !on(q, -6)) add(item(b, "d"), words ? Infinity : 0);
    }
    return list.sort((a, b) => a.area - b.area).map(({ part, kind, n }) => ({ part, kind, n }));
  };
  /* A stamp and the words on it are separate things in Word, and one thing for the person. */
  const together = x => {
    const name = x.kind === "d" && /^(Stamp \d+)( text.*)?$/.exec(all(x)[0]?.dataset.name)?.[1];
    if (!name) return [x];
    const parts = [...right.querySelectorAll("[data-d]")].filter(e => e.dataset.part === x.part && (e.dataset.name === name || e.dataset.name.startsWith(`${name} text`))).map(e => item(e, "d"));
    return parts.filter((a, i) => parts.findIndex(b => sameThing(a, b)) === i);
  };
  let pressed = null, before = null;
  right.addEventListener("dragstart", e => e.preventDefault());
  right.addEventListener("pointerdown", e => {
    if (e.button || writing || e.target === right || e.target.closest(".give") || s.later && e.target.closest("mark")) return;
    const all = under(e), has = x => s.chosen.some(c => sameThing(c, x)), held = all.find(x => has(x) && loose(x)), now = performance.now();
    // Pressed again at the same place: the thing around the one that is chosen. A double click opens the words.
    const again = before && Math.hypot(before.x - e.clientX, before.y - e.clientY) < 6 && now - before.at > 450 ? all.findLastIndex(has) : -1;
    const x = again >= 0 ? all[(again + 1) % all.length] : all[0];
    before = { x: e.clientX, y: e.clientY, at: now };
    pressed = { x, from: [e.clientX, e.clientY], more: s.many || e.ctrlKey || e.metaKey || e.shiftKey, moved: null };
    // Things on the sheet follow the mouse. A chosen one takes the other chosen ones along.
    if (!x || pressed.more) return;
    const list = held ? s.chosen : together(x);
    // After the search the mouse selects words: only what is chosen already, or has no words here, is pulled.
    if (!firm() && list.every(loose) && (held || !s.later || !e.target.closest("span"))) pressed.list = list;
  });
  right.addEventListener("pointermove", e => {
    if (!pressed?.list) return;
    const [dx, dy] = [e.clientX - pressed.from[0], e.clientY - pressed.from[1]];
    if (!pressed.moved) {
      if (Math.hypot(dx, dy) < 5) return;
      right.setPointerCapture(e.pointerId);
      if (!pressed.list.every(x => s.chosen.some(c => sameThing(c, x)))) choose(pressed.list);
      pressed.at = pressed.list.map(place).filter(Boolean);
    }
    // Nothing leaves the sheet.
    const inside = (v, side, a, b) => Math.max(...pressed.at.map(p => p.b[a] - p.r[a]), Math.min(...pressed.at.map(p => p.b[b] - p.r[b]), v));
    pressed.moved = [inside(dx, 0, "left", "right"), inside(dy, 1, "top", "bottom")];
    slide(pressed.at, pressed.moved);
  });
  const slide = (list, [dx, dy]) => { for (const { e, box } of list) { const k = box.scale / 2; e.style.translate = `${dx / k}px ${dy / k}px`; } };
  right.addEventListener("pointerup", e => {
    const p = pressed;
    pressed = null;
    if (!p) return;
    if (p.moved) { const k = p.at[0].box.scale; return void run(async () => { try { await change("move", p.list, { dx: p.moved[0] / k, dy: p.moved[1] / k }); } catch (x) { redraw(); throw x; } }); }
    if (s.later && !getSelection().isCollapsed) return;
    if (!p.x) return choose([]);
    const list = together(p.x), has = x => s.chosen.some(c => sameThing(c, x));
    choose(!p.more ? list : has(p.x) ? s.chosen.filter(c => !list.some(x => sameThing(c, x))) : [...s.chosen, ...list]);
    right.focus({ preventScroll: true });
  });
  right.addEventListener("pointercancel", () => { pressed = null; redraw(); });
  right.addEventListener("dblclick", e => {
    if (writing || !s.chosen.length || e.target.closest(".over")) return;
    // The first press may have chosen what lies around the words: a table, a drawing. The words under the pointer are meant.
    const own = words(s.chosen[0]), x = own || last.word;
    if (x && line(x)?.text.trim()) { choose([own ? s.chosen[0] : x]); run(() => write(x)); }
  });

  // ---- the keyboard
  /* Everything that can be chosen on this page, from top to bottom. */
  const things = () => {
    const list = [];
    for (const e of right.querySelectorAll(".leaf p, .leaf [data-d]")) {
      const outer = e.parentElement.closest("[data-d]"), x = item(e, e.dataset.d === undefined ? "p" : "d");
      if (!outer && (x.kind === "d" || e.textContent.trim()) && place(x) && !list.some(y => sameThing(x, y))) list.push(x);
    }
    return list;
  };
  // Several presses in a row are one step.
  let nudged = [0, 0], soon = 0;
  const nudge = (dx, dy) => {
    const list = s.chosen.map(place).filter(Boolean), k = list[0]?.box.scale;
    if (!k) return;
    nudged = [nudged[0] + dx, nudged[1] + dy];
    slide(list, nudged.map(v => v * k));
    clearTimeout(soon);
    soon = setTimeout(() => { const [x, y] = nudged; nudged = [0, 0]; if (here === screen) run(() => change("move", s.chosen, { dx: x, dy: y })); }, 500);
  };
  /* Shift and the arrows select words of the chosen line. */
  const selectWords = e => {
    const x = s.chosen[0], p = x?.kind === "p" && place(x)?.e, sel = getSelection();
    if (!p || !e.key.startsWith("Arrow") || loose(x)) return false;
    if (sel.isCollapsed) { sel.selectAllChildren(p); sel.collapseToStart(); }
    e.preventDefault();
    sel.modify("extend", ["ArrowLeft", "ArrowUp"].includes(e.key) ? "backward" : "forward", ["ArrowLeft", "ArrowRight"].includes(e.key) ? "word" : "line");
    return true;
  };
  const typed = e => {
    if (writing || s.later && (e.target.closest("mark") || e.shiftKey && selectWords(e))) return;
    // On a button Enter presses it and Tab goes on.
    if (e.currentTarget === tools && ["Enter", "Tab"].includes(e.key)) return;
    const stop = f => { e.preventDefault(); e.stopPropagation(); f(); };
    const arrows = { ArrowUp: [0, -1], ArrowDown: [0, 1], ArrowLeft: [-1, 0], ArrowRight: [1, 0] }[e.key];
    if (!s.chosen.length) { if (e.key === "Enter") stop(() => { const x = things()[0]; if (x) choose(together(x)); }); return; }
    if (e.key === "Delete" || e.key === "Backspace") return stop(() => run(remove));
    if (e.key === "Escape") return stop(() => choose([]));
    if (e.key === "Enter") { const x = words(s.chosen[0]); return stop(() => { if (x) run(() => write(x)); }); }
    if (e.key === "Tab") {
      const list = things(), at = list.findIndex(x => sameThing(x, s.chosen[0])), to = list[at + (e.shiftKey ? -1 : 1)];
      // At the end the keyboard goes on to the next button.
      if (to) stop(() => { choose(together(to)); place(to).e.scrollIntoView({ block: "nearest" }); });
      return;
    }
    if (!arrows) return;
    if (s.chosen.every(loose) && !firm()) return stop(() => nudge(arrows[0] * (e.shiftKey ? 10 : 2), arrows[1] * (e.shiftKey ? 10 : 2)));
    if (arrows[1]) stop(() => run(() => shift(arrows[1])));
  };
  for (const e of [right, tools]) e.addEventListener("keydown", typed);
  // By the place of the key: with the Russian layout it has another letter.
  const keys = e => {
    if (here !== screen) return document.removeEventListener("keydown", keys);
    if (!(e.ctrlKey || e.metaKey) || writing || !$("notice").hidden || !["KeyZ", "KeyY"].includes(e.code)) return;
    e.preventDefault();
    if (s.later) return void (e.code === "KeyZ" && !e.shiftKey && run(() => s.core ? backUndo() : decide("undo")));
    run(() => step(e.code === "KeyY" || e.shiftKey ? "compare_redo" : "compare_undo"));
  };
  document.addEventListener("keydown", keys);
  const writeLine = i => { const l = s.c.lines[i], x = { part: l.part, kind: "p", n: l.n }; choose([x]); write(x); };
  return { frame, addAt, ghosts, gone, writeLine, stamps, stamp, undoPage: () => step(s.core.undo) };
}

/* The pages are approved: a file for translation, or simply the Word document. */
const hideData = id => async () => { await core("compared", { id }); await progress(0, review, home); };
/* `own`: the document has been changed in Word. `blind`: its pages could not be shown. */
function choice(id, own, blind) {
  show(1, el("div", { className: "page" },
    el("h1", { textContent: blind ? T.choiceBlind : T.choiceTitle }), blind ? el("p", { textContent: T.choiceBlindText }) : null,
    el("div", { className: "two" },
      el("section", { className: "card" }, el("h2", { textContent: T.choiceHideTitle }), el("p", { textContent: T.choiceHideText }), button(T.choiceHide, "big", hideData(id))),
      el("section", { className: "card" }, el("h2", { textContent: T.choiceWordTitle }), el("p", {}, T.choiceWordText, el("br"), el("b", { textContent: T.realData })), button(T.choiceWord, "plain", () => word(id, true)))),
    el("p", {}, `${T.reworkHint} `, button(T.rework, "link", () => rework(id)), own ? " · " : null, own ? reworkBack(id) : null),
    blind ? null : button(T.choiceBack, "link", async () => { const { page } = await core("compare", { id }); await core("compare_page", { id, page }); await compare(id); })));
  dropped = null;
}

// ---------------------------------------------------------------- changing the document in Word

/* Gives a copy of the document to Word. Everything the person does there comes back when they save and close it. */
async function rework(id) {
  const there = await send("word_there"), mine = screen;
  const go = async () => {
    const r = await busy(T.reworkOpening, () => core("rework", { id }));
    if (mine !== screen) return;
    reworking(r, there);
    await openCopy(r);
  };
  if (there === "none") return notice(T.reworkNone, [T.close, "big", () => {}], [T.reworkTry, "plain", go]);
  await go();
}
const openCopy = r => send("open_file", { path: r.path }).catch(() => { throw T.reworkNotOpened; });
function reworking(r, there) {
  const { id } = r, line = el("p", { className: "now", "aria-live": "polite", textContent: T.reworkState.open });
  // A file that was refused once is not tried again by itself until it changes.
  let taking = false, refused = false;
  const take = async () => {
    taking = refused = true;
    try {
      const { step } = await busy(T.reworkTaking, () => core("rework_take", { id }));
      if (mine === screen) await (step === "reading" ? progress(0, review, home) : review(id));
    } finally { taking = false; }
  };
  const cancel = async () => { await core("rework_cancel", { id }); if (mine === screen) await review(id); };
  const again = async () => {
    const fresh = await core("rework", { id });
    refused = false;
    await openCopy(fresh);
  };
  show(1, el("div", { className: "page" },
    el("h1", { textContent: T.reworkTitle }), el("p", { className: "name", textContent: r.title }),
    el("ol", { className: "how" }, ...T.reworkSteps.map(textContent => el("li", { textContent }))),
    r.searched ? el("p", { textContent: T.reworkSearched }) : null,
    there === "other" ? el("div", { className: "box" }, el("p", { textContent: T.reworkOther })) : null,
    line,
    el("div", { className: "row" }, button(T.reworkTake, "big", take), button(T.reworkAgain, "plain", again), button(T.reworkCancel, "plain", () => notice(T.reworkCancelAsk, [T.reworkCancelNo, "big", () => {}], [T.reworkCancelYes, "plain", cancel]))),
    el("p", { className: "soft", textContent: T.reworkPrivate })));
  dropped = null;
  const mine = screen;
  (async () => {
    while (mine === screen) {
      const { state } = taking ? {} : await core("reworked", { id }).catch(() => ({}));
      if (mine !== screen) return;
      if (state && !taking) {
        if (line.textContent !== T.reworkState[state]) line.textContent = T.reworkState[state];
        if (state !== "ready") refused = false;
        // A question on the screen is answered first.
        else if (!refused && $("notice").hidden) await run(take);
      }
      await new Promise(r => setTimeout(r, 1000));
    }
  })();
}
const reworkBack = id => button(T.reworkBack, "link", () => notice(T.reworkBackAsk, [T.reworkBackNo, "big", () => {}], [T.reworkBackYes, "plain", async () => { await core("rework_back", { id }); await review(id); }]));

/* Saves the document as Word. `early`: its data has not been searched yet, and that can follow. */
async function word(id, early) {
  const mine = screen, { path } = await busy(T.saving, () => core("word", { id }));
  if (mine !== screen) return;
  show(1, el("div", { className: "page" },
    el("h1", { textContent: T.wordTitle }), el("p", { textContent: T.wordText }), el("div", { className: "path", textContent: path }),
    el("div", { className: "box" }, el("p", { textContent: early ? T.realData : T.realDataLater, style: "margin:0;font-size:18px" })),
    el("div", { className: "row" }, button(T.open, "big", () => send("open_file", { path })), button(T.showFile, "plain", () => send("reveal", { path })), early ? button(T.hideShort, "plain", hideData(id)) : null, button(T.again, "link", home))));
  dropped = null;
}

/* The text of one page, line by line: a press opens a line for correcting. */
function fixPage(n) {
  const s = comparing, { id, c } = s, nums = new Set(sheetsOf(s, n)), mine = screen + 1;
  const lines = c.lines.filter(l => l.text.trim() && !l.fixed && [...s.drawn.where.get(key(l)) || []].some(k => nums.has(k)));
  let open = null;
  const store = async () => {
    if (!open) return;
    const { l, area, box } = open;
    if (area.value !== l.text) {
      await core("edit", { id, paragraph: l.i, text: area.value });
      l.text = area.value;
    }
    open = null;
    if (mine === screen) { const b = line(l); box.replaceWith(b); b.focus({ preventScroll: true }); }
  };
  const edit = async (l, b) => {
    await store();
    const area = el("textarea", { value: l.text, "aria-label": T.fix, spellcheck: false, autocomplete: "off" });
    const high = () => { area.style.height = "auto"; area.style.height = `${area.scrollHeight + 4}px`; };
    const drop = () => { open = null; const b = line(l); box.replaceWith(b); b.focus({ preventScroll: true }); };
    const box = el("div", { className: "edit" }, area, el("div", { className: "row" }, button(T.fixSave, "big", store), button(T.fixCancel, "plain", drop)));
    area.addEventListener("input", high);
    area.addEventListener("keydown", e => {
      if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); run(store); }
      if (e.key === "Escape") { e.stopPropagation(); drop(); }
    });
    open = { l, area, box };
    b.replaceWith(box);
    high();
    area.focus();
  };
  const line = l => { const b = el("button", { type: "button", className: "line", textContent: l.text }); b.addEventListener("click", () => run(() => edit(l, b))); return b; };
  const img = el("img", { alt: T.yours });
  // The sheets are drawn anew from what the core has stored.
  const back = async () => { await store(); await compare(id); };
  show(1, el("div", { className: "compare fixing" },
    el("div", { className: "bar-top" }, el("div", {}, el("h1", { textContent: T.fixPage(n) }), el("p", { className: "soft", textContent: lines.length ? T.fixPageHelp : T.fixPageEmpty }))),
    el("section", { className: "side-one" }, el("h2", { textContent: T.yours }), el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.yours }, el("div", { className: "shot" }, img))),
    el("section", { className: "side-two" }, el("h2", { textContent: T.inWord }), el("div", { className: "view lines" }, ...lines.map(line))),
    el("div", { className: "row stick" }, button(T.fixPageBack, "big", back))));
  dropped = null;
  run(async () => { const src = await core("sheet", { id, page: n }).catch(() => null); if (src) img.src = src; });
}

// ---------------------------------------------------------------- review

let leaks = new Set();
let current = null;          // the review on the screen
let asSent = null;           // the saved document, while its page is shown as the translator gets it
let queue = Promise.resolve(); // decisions go to the core one after another
/* How the data of a document stand: everything the search has found, in one number. */
const found = r => r.doubts + r.paragraphs.reduce((sum, p) => sum + p.pieces.filter(x => x.kind && x.kind !== "Doubt").length, 0);
/* The file for the translator, on the same page and with the same tools. */
async function lookSent(c) { asSent = c; await review(c.id); }
async function review(id) {
  if (asSent?.id !== id) asSent = null;
  leaks = new Set(); place = -1; handled = editing = null;
  const mine = screen, r = await core("review", { id });
  if (mine !== screen) return;
  if (r.rework) return reworking(r, await send("word_there"));
  if (r.compare) return r.agreed ? choice(id, r.own) : compare(id);
  drawReview(r, true);
  await returnTo(id);
}
/* A decision is one command and one Undo. Nothing is drawn if the person has left the screen. */
function decide(command, args) {
  closeBubble();
  const mine = screen, id = current.id;
  const job = queue.then(async () => {
    // Words being corrected at this moment count too.
    await storeText();
    const r = same(await core(command, { id, ...args, known: current.state }));
    if (mine !== screen) return;
    // A place where something was decided is no longer an open warning.
    const old = new Map(current.paragraphs.map(p => [p.i, JSON.stringify(p.pieces)]));
    for (const p of r.paragraphs) if (leaks.has(p.i) && old.get(p.i) !== JSON.stringify(p.pieces)) leaks.delete(p.i);
    drawReview(r);
  });
  queue = job.catch(() => {});
  return job;
}
const undo = () => decide("undo");
/* The pages are not sent again while they are the same. */
function same(r) {
  if (!r.parts) Object.assign(r, { parts: current.parts, lines: current.lines, gone: current.gone });
  return r;
}

/* The paragraph at the top of the window is remembered by its number, so that the person comes back to it. */
function rememberPlace() {
  const doc = document.querySelector(".doc");
  if (!doc || !current || paging) return;
  const top = doc.getBoundingClientRect().top, line = [...document.querySelector(".sheet").children].find(p => p.getBoundingClientRect().bottom > top + 1);
  try {
    if (!line || line === line.parentElement.firstElementChild) localStorage.removeItem("place");
    else localStorage.setItem("place", JSON.stringify([current.id, +line.dataset.i]));
  } catch { /* the document opens at its beginning */ }
}
async function returnTo(id) {
  let place = null;
  try { place = JSON.parse(localStorage.getItem("place")); } catch { /* from the beginning */ }
  if (paging) return;
  const line = place && place[0] === id && document.querySelector(`.sheet [data-i="${+place[1]}"]`);
  if (line) await reveal(line, "start");
}

// Pictures come only when they are about to be seen.
const pictures = new Map();
const arriving = new IntersectionObserver(all => {
  for (const { target, isIntersecting } of all) {
    if (!isIntersecting) continue;
    arriving.unobserve(target);
    const { paragraph, index } = target.dataset, id = current.id, key = `${id} ${paragraph} ${index}`;
    if (!pictures.has(key)) pictures.set(key, core("picture", { id, paragraph: +paragraph, index: +index }));
    pictures.get(key).then(src => { target.src = src; }, () => { pictures.delete(key); target.replaceWith(noPicture()); });
  }
}, { rootMargin: "600px" });
/* Words of the window inside the document are drawn by the style: the text of a line must stay the text of the document. */
const noPicture = () => el("span", { className: "none", "data-text": T.noPicture });

function drawLine(p) {
  const line = el("p", { className: [p.table && "table", p.unchecked && "unchecked", leaks.has(p.i) && "leak"].filter(Boolean).join(" ") });
  line.dataset.i = p.i;
  line.tabIndex = -1;
  if (p.look) line.append(el("button", { type: "button", className: "look", "data-text": T.look(p.look), "aria-label": T.look(p.look), on: { click: () => run(() => openLook(p.look)) } }));
  for (const x of p.pieces) {
    if (!x.kind) { line.append(x.text); continue; }
    const m = markOf(x, p.i, x.text);
    line.append(m);
  }
  (p.pictures || []).forEach((known, index) => {
    if (!known) return line.append(noPicture());
    const img = el("img", { alt: T.picture });
    Object.assign(img.dataset, { paragraph: p.i, index });
    line.append(img);
    arriving.observe(img);
  });
  return line;
}

/* What is hidden, what is asked, and the way on. */
function sideOf(r, paged) {
  const groups = new Map();
  for (const p of r.paragraphs) for (const x of p.pieces) {
    if (!x.kind || x.kind === "Doubt" || x.open) continue;
    const kind = GROUP[x.kind] || x.kind;
    if (!groups.has(kind)) groups.set(kind, new Map());
    const g = groups.get(kind), key = x.text.toLowerCase();
    if (!g.has(key)) g.set(key, { text: x.text, mock: x.mock, at: { paragraph: p.i, from: x.from } });
  }
  const side = el("div", { className: "scroll" });
  if (r.old) side.append(el("div", { className: "box" }, el("h2", { textContent: T.oldTitle }), el("p", { textContent: T.oldHelp })));
  if (r.doubts) side.append(el("div", { className: "box" }, el("h2", { textContent: T.doubts(r.doubts) }), el("p", { textContent: T.doubtsHelp }), doubtWords(), el("div", { className: "row" }, button(T.hideAll, "plain", () => decide("hide_all")), button(T.keepAll, "plain", () => decide("keep_all")), button(T.next, "link", nextDoubt))));
  if (r.unchecked) side.append(el("div", { className: "box" }, el("h2", { textContent: T.uncheckedTitle }), el("p", { textContent: T.uncheckedHelp }), el("div", { className: "row" }, button(T.uncheckedShow, "plain", nextUnchecked), button(T.checked, "plain", () => decide("checked")))));
  if (r.seen.length) side.append(el("div", { className: "box" }, el("h2", { textContent: T.seenTitle }), el("p", { textContent: T.seenHelp })));
  if (r.kinds.length) side.append(el("div", { className: "kinds" }, el("h2", { textContent: T.kindsTitle }), el("p", { className: "soft", textContent: T.kindsHelp }), ...r.kinds.map(k => {
    const input = el("input", { type: "checkbox", role: "switch", checked: k.on, "data-key": `kind ${k.name}` });
    input.addEventListener("change", () => run(() => decide("kind", { name: k.name, on: input.checked })));
    return el("label", {}, input, el("span", { textContent: T.groups[k.name] }), el("b", { textContent: k.count }));
  })));
  if (groups.size || !r.doubts) side.append(el("h2", { textContent: groups.size ? T.list : T.nothing }));
  for (const kind of Object.keys(T.groups)) {
    if (!groups.has(kind)) continue;
    const g = groups.get(kind);
    side.append(el("h3", { textContent: `${T.groups[kind]}: ${g.size}` }), el("ul", {}, ...[...g.values()].map(x => {
      const b = button(T.showIt, "link", () => decide("show", x.at));
      b.setAttribute("aria-label", `${T.showIt}: ${x.text}`);
      return el("li", {}, el("span", { textContent: asSent ? T.standIn(x.text, x.mock || T.noMock) : x.text }), b);
    })));
  }
  const back = button(T.undo, "plain", undo);
  back.disabled = !r.undo;
  // On a drawn page Undo stands above it, as at every other step.
  const end = el("div", { className: "end" }, r.fresh ? el("p", { textContent: T.freshNote }) : null, paged ? null : back, asSent && !r.old ? button(T.sentDone, "big", () => saved(asSent)) : button(r.old ? T.saveFixed : T.save, "big", save));
  // Save comes before the document in the Tab order: hundreds of marked words would stand in the way.
  const aside = el("aside", { className: "side" }, end, side);
  [...aside.querySelectorAll("button")].forEach(b => { b.dataset.key = b.getAttribute("aria-label") || b.textContent; });
  return aside;
}

function drawReview(r, fresh) {
  if (fresh ? openPages(r) : paging) return void (fresh || drawPages(r));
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

  const aside = sideOf(r), side = aside.querySelector(".scroll"), end = aside.querySelector(".end");
  aside.inert = !!document.querySelector(".pane");
  if (drawn) document.querySelector(".side").replaceWith(aside);
  else show(1, el("div", { className: "review" }, aside, page(sheet)));
  if (fresh) document.querySelector(".doc h1").after(el("p", { className: "box", textContent: T.notDrawn }));
  [side.scrollTop] = keep;
  const words = side.querySelector(".words");
  if (words) words.scrollTop = keep[1];
  dropped = null;
  movePen(null);

  // The keyboard stays where the person was: on the same button or at the place just decided.
  if (!drawn || !$("notice").hidden) return;
  if (spot) (markAt(spot) || document.querySelector(`.sheet [data-i="${spot.paragraph}"]`) || $("screen")).focus({ preventScroll: true });
  else if (sideFocus) ([...aside.querySelectorAll("button, input")].find(b => b.dataset.key === sideFocus && !b.disabled) || end.querySelector(".big")).focus({ preventScroll: true });
}
const GROUP = { City: "Address", Email: "Phone", Url: "Phone" };

/* The document with its heading, and the pencil that follows the paragraph under the mouse or the keyboard. */
function page(sheet) {
  sheet.tabIndex = 0;
  sheet.setAttribute("role", "document");
  sheet.setAttribute("aria-label", T.sheetLabel);
  const pen = el("button", { type: "button", id: "pen", hidden: true, title: T.fix, "aria-label": T.fix, tabIndex: -1, textContent: "✎" });
  pen.addEventListener("click", () => run(() => editText(+pen.dataset.i)));
  const paper = el("div", { className: "paper" }, sheet, pen);
  paper.addEventListener("mousemove", e => { const line = e.target.closest(".sheet > p"); if (line) movePen(line); });
  sheet.addEventListener("focusin", e => { const line = e.target.closest(".sheet > p"); if (line) movePen(line); });
  sheet.addEventListener("keydown", sheetKeys);
  const doc = el("div", { className: "doc" }, el("h1", { textContent: T.reviewTitle }), el("p", { textContent: T.reviewHelp }), el("p", { className: "soft" }, `${T.reworkHint} `, button(T.rework, "link", reworkSearched)), paper);
  let later = 0;
  doc.addEventListener("scroll", () => { clearTimeout(later); later = setTimeout(rememberPlace, 400); });
  return doc;
}
/* The words being corrected at this moment belong to the document too. */
async function reworkSearched() {
  closeBubble();
  await queue;
  await storeText();
  const { id } = current;
  notice(T.reworkAsk, [T.rework, "big", () => rework(id)], [T.reworkNo, "plain", () => {}]);
}
function movePen(line) {
  const pen = $("pen");
  if (!pen) return;
  if (!line) return void (pen.hidden = true);
  const p = current.paragraphs.find(p => p.i === +line.dataset.i);
  pen.hidden = !p || p.fixed || !p.pieces.length;
  pen.dataset.i = line.dataset.i;
  pen.style.top = `${line.offsetTop}px`;
}
/* The whole review works from the keyboard: arrows choose a paragraph, Enter corrects it, Shift with arrows selects. */
function sheetKeys(e) {
  if (e.target.closest(".edit, button")) return;
  const line = e.target.closest(".sheet > p"), sheet = document.querySelector(".sheet"), s = getSelection();
  if (e.shiftKey && e.key.startsWith("Arrow") && line) {
    if (s.rangeCount && !s.isCollapsed) return; // the browser goes on by itself
    e.preventDefault();
    const start = e.target.tagName === "MARK" ? e.target : line, back = e.key === "ArrowLeft" || e.key === "ArrowUp";
    s.selectAllChildren(start);
    if (back) s.collapseToEnd(); else s.collapseToStart();
    s.modify("extend", back ? "backward" : "forward", e.key === "ArrowLeft" || e.key === "ArrowRight" ? "word" : "line");
    return;
  }
  if (e.shiftKey || e.ctrlKey || e.altKey) return;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    s.removeAllRanges();
    const next = !line ? sheet.firstElementChild : e.key === "ArrowDown" ? line.nextElementSibling : line.previousElementSibling;
    if (next) { (next.querySelector("textarea") || next).focus({ preventScroll: true }); next.scrollIntoView({ block: "nearest" }); }
  } else if (e.key === "Enter" && line && e.target === line) {
    e.preventDefault();
    run(() => editText(+line.dataset.i));
  }
}

// ---------------------------------------------------------------- the same pages with everything hidden marked

/* The review shows the pages of the step before, drawn by the same code from the same file. */
function openPages(r) {
  const drawn = drawAll(r);
  if (!drawn) return false;
  let at = null;
  try { at = JSON.parse(localStorage.getItem("place")); } catch { /* from the beginning */ }
  const s = { id: r.id, c: r, drawn, chosen: [], many: false, zoom: 1, look: false };
  current = r;
  s.n = at && at[0] === r.id && r.lines[at[1]] ? pageOf(s, +at[1]) : 1;
  const aside = sideOf(r, true);
  show(1, el("div", { className: "review" }, aside, el("div", { className: "doc paper-view" })));
  paging = s;
  dropped = null;
  showPaper(s.n);
  return true;
}
/* Pages of the paper, or sheets where there is no paper. */
function pagesOf(s) {
  const { looks, starts, lines } = s.c, paper = looks.length && looks.every((n, i) => n === i + 1);
  if (!paper) return { count: s.drawn.sheets.length, sheets: n => [n - 1] };
  const as = { c: { pages: looks.length, starts, lines }, drawn: s.drawn };
  return { count: looks.length, sheets: n => sheetsOf(as, n) };
}
function pageOf(s, i) {
  const sheet = Math.min(...s.drawn.where.get(key(s.c.lines[i])) || [0]), { count, sheets } = pagesOf(s);
  for (let n = 1; n <= count; n++) if (sheets(n).includes(sheet)) return n;
  return 1;
}
/* The answer of the core after any decision or change. */
function drawPages(r) {
  const s = paging, focus = document.activeElement, spot = !focus || focus === document.body || $("bubble").contains(focus) || focus.closest("mark") ? handled : null;
  const old = document.querySelector(".side"), sideFocus = focus?.closest(".side")?.contains(focus) ? focus.dataset.key : null;
  const keep = [old.querySelector(".scroll").scrollTop, old.querySelector(".words")?.scrollTop || 0];
  if (r.state !== s.c.state) {
    s.drawn = drawAll(r, s.drawn);
    if (!s.drawn) return void drawReview(r, true);
  }
  s.c = current = r;
  s.chosen = r.items || [];
  const aside = sideOf(r, true), words = aside.querySelector(".words");
  aside.inert = old.inert;
  old.replaceWith(aside);
  aside.querySelector(".scroll").scrollTop = keep[0];
  if (words) words.scrollTop = keep[1];
  const item = s.chosen[0], line = item?.kind === "p" && r.lines.find(l => l.part === item.part && l.n === item.n), to = line ? pageOf(s, line.i) : s.n;
  if (to !== s.n || s.n > pagesOf(s).count) showPaper(Math.min(to, pagesOf(s).count)); else s.redraw();
  if (!$("notice").hidden) return;
  if (spot) (markAt(spot) || document.querySelector(".side-two .view")).focus({ preventScroll: true });
  else if (sideFocus) ([...aside.querySelectorAll("button, input")].find(b => b.dataset.key === sideFocus && !b.disabled) || aside.querySelector(".big")).focus({ preventScroll: true });
}
function showPaper(n) {
  const s = paging, { id } = s, here = screen, { count, sheets } = pagesOf(s);
  s.n = n;
  const right = el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.sheetLabel }), tools = el("div", { className: "tools", role: "toolbar", "aria-label": T.inWord }), notes = el("div", { className: "notes" });
  const go = (text, k) => { const b = button(text, "plain", async () => { await storeText(); showPaper(k); }); b.disabled = k < 1 || k > count; return b; };
  const zoom = by => { s.zoom = ZOOMS[Math.min(Math.max(ZOOMS.indexOf(s.zoom) + by, 0), ZOOMS.length - 1)]; fit(); };
  const smaller = button(T.smaller, "plain", () => zoom(-1)), larger = button(T.larger, "plain", () => zoom(1));
  const look = s.c.looks[n - 1] === n ? button(T.showOriginal, "plain", () => openLook(n)) : null;
  document.querySelector(".paper-view").replaceChildren(
    el("div", { className: "bar-top" }, el("h1", s.core ? { textContent: s.c.firm ? T.backFirmPage : T.backPage, title: s.c.firm ? T.backFirmHelp : T.backPageHelp } : asSent ? { textContent: T.sentTitle, title: T.sentHelp } : { textContent: T.reviewTitle, title: T.reviewHelp }), el("div", { className: "row" }, go(T.compareBack, n - 1), el("b", { className: "count", textContent: T.comparePage(n, count), "aria-live": "polite" }), go(T.compareNext, n + 1), smaller, larger, look, s.core ? null : button(T.rework, "link", reworkSearched))),
    tools, el("section", { className: "side-two" }, right), notes);
  s.later = r => { if (here === screen) s.took ? s.took(r) : drawReview(same(r)); };
  s.store = null;
  s.goTo = i => { const to = pageOf(s, i); if (to !== s.n) showPaper(to); };
  const hand = s.hand = byHand(s, { n, right, tools, here, redraw: () => fit() });
  const fit = () => {
    const h = right.scrollHeight - right.clientHeight, was = h > 0 ? right.scrollTop / h : 0, x = right.scrollLeft;
    smaller.disabled = s.zoom === ZOOMS[0];
    larger.disabled = s.zoom === ZOOMS.at(-1);
    let pictures = 0;
    right.replaceChildren(...sheets(n).map(k => {
      const scale = Math.max(100, right.clientWidth - 2) * s.zoom / s.drawn.sheets[k].width, b = s.drawn.open(k, scale);
      b.scale = scale;
      paint(b, s, k);
      pictures += fill(s, b);
      return b;
    }));
    right.scrollTo(x, (right.scrollHeight - right.clientHeight) * was);
    hand.ghosts();
    hand.frame();
    s.marked?.();
    notes.replaceChildren(...[hand.gone(), pictures && !s.c.firm && el("p", { textContent: s.core && !s.c.firm ? T.grayBack : asSent ? T.graySent : T.keptShort(pictures) })].filter(Boolean));
  };
  s.redraw = fit;
  fit();
  // The notes have taken room.
  if (notes.children.length) fit();
  let wide = right.clientWidth;
  const watch = new ResizeObserver(() => {
    if (here !== screen || !right.isConnected) return watch.disconnect();
    if (Math.abs(right.clientWidth - wide) > 1) { wide = right.clientWidth; fit(); }
  });
  watch.observe(right);
  try {
    const first = s.c.lines.find(l => sheets(n).some(k => s.drawn.where.get(key(l))?.has(k)));
    if (n > 1 && first) localStorage.setItem("place", JSON.stringify([id, first.i])); else localStorage.removeItem("place");
  } catch { /* the document opens at its beginning */ }
  if (document.querySelector(".pane")) run(() => look ? openLook(n) : closeLook());
}
/* Fetches the pictures of a sheet. Says how many there are. */
function fill(s, box) {
  const names = new Set();
  for (const i of box.pictures) {
    const name = `${i.dataset.part} ${i.dataset.link}`;
    if (i.dataset.gone === undefined) { names.add(name); if (!s.c.firm) i.classList.add("kept"); }
    // The translator gets a grey field of the same size.
    if (asSent || s.core && !s.c.firm) { i.classList.add("gray"); continue; }
    (s.crops ??= new Map()).has(name) || s.crops.set(name, core("crop", { id: s.id, part: i.dataset.part, link: i.dataset.link }).catch(() => ""));
    s.crops.get(name).then(src => { if (src) i.src = src; });
  }
  return names.size;
}
/* The letters of a drawn line and their places in the text of the core. Numbers of lists and of pages are not in it. */
function spotsOf(p, text) {
  const plain = t => t.replace(/\u2011/g, "-").replace(/\u00a0/g, " "), all = plain(text), out = [];
  const walk = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
  let from = 0;
  for (let node = walk.nextNode(); node; node = walk.nextNode()) {
    if (!node.length || node.parentElement.closest("p") !== p || node.parentElement.dataset.field) continue;
    const at = all.indexOf(plain(node.data), from);
    if (at < 0 || node.length < 8 && /[\p{L}\p{N}]/u.test(all.slice(from, at))) continue;
    out.push({ node, at });
    from = at + node.length;
  }
  return out;
}
/* Colours what is hidden and what is asked, right on the letters: no letter moves. */
function paint(box, s, sheet) {
  const lines = s.byKey?.c === s.c ? s.byKey.map : new Map(s.c.paragraphs.map(p => [key(s.c.lines[p.i]), p]));
  s.byKey = { c: s.c, map: lines };
  for (const p of box.querySelectorAll("p[data-n]")) {
    const name = `${p.dataset.part} ${p.dataset.n}`, line = lines.get(name);
    if (!line || !s.drawn.where.get(name)?.has(sheet)) continue;
    p.dataset.i = line.i;
    if (line.unchecked) { p.classList.add("doubtful"); p.title = T.uncheckedLine; }
    if (line.fresh) { p.classList.add("fresh"); p.title = T.freshNote; }
    if (leaks.has(line.i)) p.classList.add("leak");
    const spots = spotsOf(p, s.c.lines[line.i].text), marks = [], told = new Set();
    let from = 0;
    for (const x of line.pieces) { if (x.kind) marks.push({ x, from, to: from + x.text.length }); from += x.text.length; }
    p.spots = marks.length ? spots.flatMap(({ node, at }) => {
      const inside = marks.filter(m => m.from < at + node.length && m.to > at);
      if (!inside.length) return [{ node, at }];
      const out = [], text = node.data, put = (a, b, m) => {
        if (a >= b) return;
        // As the translator gets it: the words of the stand-in, once, in the look of the first letters.
        const whole = m && (s.core ? m.x.mock : asSent && m.x.kind !== "Doubt" && !m.x.open) ? [m.from, m.to] : null;
        const t = document.createTextNode(!whole ? text.slice(a - at, b - at) : told.has(m) ? "" : m.x.mock || T.noMock);
        told.add(m);
        out.push({ node: t, at: a, whole, e: m ? (s.markOf || markOf)(m.x, line.i, t) : t });
      };
      let done = at;
      for (const m of inside) { put(done, Math.max(done, m.from)); put(Math.max(done, m.from), Math.min(m.to, at + text.length), m); done = Math.min(m.to, at + text.length); }
      put(done, at + text.length);
      node.replaceWith(...out.map(o => o.e));
      return out;
    }) : spots;
    // A mark that cannot be shown on the letters must not go unnoticed.
    if (marks.some(m => !p.spots.some(o => o.e?.dataset?.from === String(m.x.from)))) { p.classList.add("leak"); p.title = T.hiddenHere(marks.filter(m => !m.x.open).map(m => m.x.text).join(", ")); }
  }
}
/* A mark in the text. The first of its pieces can be reached with the keyboard. */
function markOf(x, i, inside) {
  const m = el("mark", { className: x.open ? `${x.kind} open` : x.kind, tabIndex: x.open ? -1 : 0, title: x.open ? `${T.kinds[x.kind]}. ${T.shown}` : T.kinds[x.kind], role: "button" }, inside);
  m.dataset.from = x.from;
  const open = () => markBubble(m, x, { paragraph: i, from: x.from });
  m.addEventListener("click", () => { if (!String(getSelection())) open(); });
  m.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); e.stopPropagation(); open(); } });
  return m;
}

// ---------------------------------------------------------------- correcting the text

let editing = null; // the paragraph being corrected: its number, the field and the text before
async function editText(i) {
  closeBubble();
  await queue;
  await storeText();
  if (paging) return paging.hand.writeLine(i);
  const line = document.querySelector(`.sheet > p[data-i="${i}"]`), p = current.paragraphs.find(p => p.i === i);
  if (!line || !p || p.fixed) return;
  const was = p.pieces.map(x => x.text).join("");
  const area = el("textarea", { value: was, "aria-label": T.fix, spellcheck: false, autocomplete: "off" });
  const fit = () => { area.style.height = "auto"; area.style.height = `${area.scrollHeight + 4}px`; };
  const box = el("div", { className: "edit" }, area, el("p", { className: "soft", textContent: T.fixHelp }), el("div", { className: "row" }, button(T.fixSave, "big", () => finishText(i)), button(T.fixCancel, "plain", () => closeText(i))));
  box.dataset.i = i;
  box.shows = line.shows;
  area.addEventListener("input", fit);
  area.addEventListener("keydown", e => {
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); run(() => finishText(i)); }
    if (e.key === "Escape") { e.stopPropagation(); closeText(i); }
  });
  editing = { i, area, was };
  line.replaceWith(box);
  $("pen").hidden = true;
  fit();
  area.focus();
  box.scrollIntoView({ block: "nearest" });
}
/* Puts the paragraph back as it was. */
function closeText(i) {
  const box = document.querySelector(".sheet > .edit");
  editing = null;
  if (!box) return;
  const line = drawLine(current.paragraphs.find(p => p.i === i));
  line.shows = box.shows;
  box.replaceWith(line);
  line.focus({ preventScroll: true });
}
/* Sends the corrected text to the core. If it is refused, the field stays open with everything typed. */
async function storeText() {
  await storeTyped();
  if (paging?.store) return paging.store();
  if (!editing) return;
  const { i, area, was } = editing, mine = screen;
  if (area.value === was) return closeText(i);
  const r = await core("edit", { id: current.id, paragraph: i, text: area.value });
  if (mine !== screen) return;
  closeText(i);
  drawReview(r);
}
async function finishText(i) {
  const job = queue.then(storeText);
  queue = job.catch(() => {});
  await job;
  document.querySelector(`.sheet > p[data-i="${i}"]`)?.focus({ preventScroll: true });
}

// ---------------------------------------------------------------- the scan next to the text

async function openLook(n) {
  const src = await core("look", { id: current.id, page: n }), grid = document.querySelector(".review");
  if (!grid) return;
  const at = current.looks.indexOf(n), img = el("img", { src, alt: T.lookTitle(n) });
  const larger = button(T.lookLarger, "plain", () => { larger.textContent = pane.classList.toggle("large") ? T.lookSmaller : T.lookLarger; });
  const go = (text, k) => { const b = button(text, "plain", () => openLook(current.looks[k])); b.disabled = !(k in current.looks); return b; };
  const close = button(T.lookClose, "big", closeLook);
  const pane = el("section", { className: "pane", "aria-label": T.lookTitle(n) }, el("h2", { textContent: T.lookTitle(n) }), el("div", { className: "row" }, close, larger, go(T.lookBack, at - 1), go(T.lookNext, at + 1)), el("div", { className: "scroll" }, img));
  // The page and its original are turned together.
  if (paging) pane.querySelector(".row").replaceChildren(close, larger);
  const old = grid.querySelector(".pane"), shown = document.querySelector(`.sheet .look[aria-label="${T.look(n)}"]`);
  if (old) old.replaceWith(pane); else grid.append(pane);
  grid.classList.add("looking");
  document.querySelector(".side").inert = true;
  if (shown) await reveal(shown, "start");
  close.focus({ preventScroll: true });
}
function closeLook() {
  const pane = document.querySelector(".pane");
  if (!pane) return;
  pane.remove();
  document.querySelector(".review").classList.remove("looking");
  document.querySelector(".side").inert = false;
  document.querySelector(".sheet, .side-two .view").focus({ preventScroll: true });
}

const LINE = i => `.sheet [data-i="${i}"], .side-two [data-i="${i}"]`;
/* A page holds the text of its neighbours too, out of sight. */
function inSight(e) {
  const b = e.closest(".leaves")?.getBoundingClientRect();
  return !b || [...e.getClientRects()].some(r => r.left < b.right - 1 && r.right > b.left + 1);
}
/* The mark at this place, or the next one after it. */
function markAt({ paragraph, from }) {
  const lines = [...document.querySelectorAll(LINE(paragraph))].filter(inSight);
  return lines.flatMap(line => [...line.querySelectorAll("mark")]).find(m => +m.dataset.from >= from);
}

async function save(anyway, hidden = []) {
  const mine = screen;
  await queue;
  await storeText();
  if (mine !== screen) return;
  const { id, unchecked, doubts } = current;
  if (unchecked) return notice(T.uncheckedAsk, [T.uncheckedShow, "big", nextUnchecked], [T.checked, "plain", async () => { await decide("checked"); await save(); }]);
  if (doubts) return askDoubts(T.doubtsAsk(doubts));
  const s = await busy(T.saving, () => core("save", { id, anyway: anyway === true }));
  if (mine !== screen) return;
  if (s.step === "reading") {
    // The model reads what was changed. Only when it finds nothing new, saving goes on by itself.
    const had = found(current);
    return progress(1, async () => {
      await review(id);
      if (current.unchecked || current.doubts || found(current) !== had) return notice(T.foundMore);
      await save(anyway, hidden);
    }, () => review(id));
  }
  if (!s.leaks) return saved({ id, masked: s.path, from: s.lang, unsure: s.unsure, unchecked: s.unchecked });
  leaks = new Set(s.leaks);
  const r = await core("review", { id });
  if (mine !== screen) return;
  drawReview(r);
  if (s.asked) return askDoubts(T.leaksAsk(s.asked));
  if (!s.leaks.length) return notice(T.leaksHidden);
  const first = () => showLine(Math.min(...s.leaks));
  first();
  const lines = async () => { leaks = new Set(); await decide("hide_lines", { paragraphs: s.leaks }); await save(false, s.leaks); };
  // Hidden whole and still in doubt: the same offer again would lead nowhere.
  if (s.unsure && s.leaks.every(i => hidden.includes(i))) return notice(T.unsureStill, [T.saveAnyway, "big", () => save(true)], [T.show, "plain", first]);
  if (s.unsure) return notice(T.unsure, [T.hideLines, "big", lines], [T.show, "plain", first], [T.saveAnyway, "link", () => save(true)]);
  notice(T.leaks, [T.show, "big", first]);
}

/* Decide about all marked places at once and go on saving. */
function askDoubts(text) {
  const all = command => async () => { leaks = new Set(); await decide(command); await save(); };
  notice(text, [T.show, "plain", nextDoubt], [T.hideAll, "big", all("hide_all")], [T.keepAll, "plain", all("keep_all")]);
  const list = doubtWords(closeNotice);
  $("notice").querySelector("p").after(list);
}
/* The words in doubt in one list, so that a glance is enough. A click shows the place. */
function doubtWords(first = () => {}) {
  const words = new Map();
  for (const d of doubtPlaces()) if (!words.has(d.text.toLowerCase())) words.set(d.text.toLowerCase(), d);
  return el("div", { className: "words" }, ...[...words.values()].map(d => button(d.text, "link", async () => { first(); await pointAt(d); })));
}
const doubtPlaces = () => current.paragraphs.flatMap(p => p.pieces.filter(x => x.kind === "Doubt").map(x => ({ paragraph: p.i, from: x.from, text: x.text })));
async function pointAt(at) {
  if (paging) paging.goTo(at.paragraph);
  const m = markAt(at);
  if (m) await point(m);
}
async function showLine(i) {
  if (paging) paging.goTo(i);
  const line = [...document.querySelectorAll(LINE(i))].find(inSight);
  if (line) await reveal(line, "center");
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
  const all = current.paragraphs.filter((p, n, list) => p.unchecked && !list[n - 1]?.unchecked);
  if (!all.length) return;
  place = (place + 1) % all.length;
  await showLine(all[place].i);
}
let handled = null; // the place opened last
async function nextDoubt() {
  const all = doubtPlaces();
  if (!all.length) return;
  const after = d => !handled || d.paragraph > handled.paragraph || d.paragraph === handled.paragraph && d.from > handled.from;
  await pointAt(all.find(after) || all[0]);
}

const canFix = i => !current.paragraphs.find(p => p.i === i).fixed;
function bubble(rect, ...children) {
  const b = $("bubble");
  b.replaceChildren(...children.filter(Boolean));
  b.hidden = false;
  const w = b.offsetWidth, h = b.offsetHeight;
  b.style.left = Math.max(8, Math.min(rect.left, innerWidth - w - 8)) + "px";
  b.style.top = (rect.bottom + h + 12 < innerHeight ? rect.bottom + 8 : Math.max(8, rect.top - h - 8)) + "px";
}
function closeBubble() { $("bubble").hidden = true; }
function markBubble(m, x, at) {
  handled = at;
  const buttons = x.kind === "Doubt"
    ? [button(T.hideIt, "big", () => decide("hide", { ...at, to: at.from + x.text.length })), button(T.keepIt, "plain", () => decide("keep", at))]
    : x.open ? [button(T.hideIt, "big", () => decide("hide", { ...at, to: at.from + x.text.length }))]
    : asSent ? [button(T.showIt, "big", () => decide("show", at)), button(T.otherIt, "plain", () => decide("other", at))]
    : [button(T.showIt, "big", () => decide("show", at))];
  if (canFix(at.paragraph)) buttons.push(button(T.fix, "plain", () => editText(at.paragraph)));
  bubble(m.getBoundingClientRect(), asSent && !x.open && x.kind !== "Doubt" ? el("p", { className: "real" }, T.reallyHere, el("b", { textContent: x.text })) : null, el("div", { className: "row" }, ...buttons), el("p", { textContent: T.everywhere }));
  $("bubble").querySelector("button").focus();
}
/* The selected part of every paragraph the selection touches. */
function selected(range) {
  const parts = [], lines = new Map();
  for (const p of paging ? document.querySelectorAll(".side-two [data-i]") : []) {
    if (!range.intersectsNode(p) || !p.spots || !inSight(p)) continue;
    for (const { node, at, whole } of p.spots) {
      if (!range.intersectsNode(node)) continue;
      if (whole) {
        const had = lines.get(p.dataset.i) || { paragraph: +p.dataset.i, from: Infinity, to: 0 };
        lines.set(p.dataset.i, { ...had, from: Math.min(had.from, whole[0]), to: Math.max(had.to, whole[1]) });
        continue;
      }
      const a = node === range.startContainer ? range.startOffset : 0, b = node === range.endContainer ? range.endOffset : node.length;
      if (a >= b) continue;
      const had = lines.get(p.dataset.i) || { paragraph: +p.dataset.i, from: Infinity, to: 0 };
      lines.set(p.dataset.i, { ...had, from: Math.min(had.from, at + a), to: Math.max(had.to, at + b) });
    }
  }
  if (paging) return [...lines.values()].filter(x => paging.c.lines[x.paragraph].text.slice(x.from, x.to).trim());
  for (const p of document.querySelectorAll(".sheet > p")) {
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
/* Everything inside the selection at once, over paragraphs and table cells: one decision, one Undo. */
function selectionBubble() {
  const s = getSelection();
  if (!s.rangeCount || s.isCollapsed || !document.querySelector(".sheet, .paper-view") || editing && editing.area === document.activeElement) return;
  const range = s.getRangeAt(0), parts = selected(range);
  if (!parts.length) return;
  if (paging?.selected) return paging.selected(range, parts);
  const all = command => () => {
    s.removeAllRanges();
    handled = parts[0];
    return decide(command, parts.length > 1 || command === "show" ? { parts } : parts[0]);
  };
  const open = button(T.showIt, "big", all("show"));
  open.disabled = ![...document.querySelectorAll(".sheet mark:not(.open), .paper-view mark:not(.open)")].some(m => range.intersectsNode(m));
  const row = el("div", { className: "row" }, button(T.hideIt, "big", all("hide")), open);
  if (parts.length === 1 && canFix(parts[0].paragraph)) row.append(button(T.fix, "plain", () => editText(parts[0].paragraph)));
  bubble(range.getBoundingClientRect(), row, el("p", { textContent: T.everywhere }));
}
let selecting = false;
document.addEventListener("mousedown", e => {
  if (!$("bubble").contains(e.target)) closeBubble();
  selecting = !!e.target.closest(".doc") && !e.target.closest(".edit, button, .over");
});
// The button may be let go outside the page.
document.addEventListener("mouseup", () => { if (selecting) setTimeout(selectionBubble, 0); selecting = false; });
document.addEventListener("keyup", e => { if ((e.shiftKey || e.key === "Shift") && document.querySelector(".sheet, .paper-view") && $("notice").hidden) selectionBubble(); });
document.addEventListener("wheel", closeBubble, { passive: true });
// Next to the words just selected, not after all the marked words of the document.
document.addEventListener("keydown", e => {
  if (e.key !== "Tab" || $("bubble").hidden || $("bubble").contains(document.activeElement)) return;
  e.preventDefault();
  $("bubble").querySelector("button:enabled").focus();
});
document.addEventListener("keydown", e => {
  if (e.key !== "Escape") return;
  if (!$("notice").hidden) return closeNotice();
  if ($("bubble").hidden) return closeLook();
  closeBubble();
  if (handled) (markAt(handled) || $("screen")).focus({ preventScroll: true });
});

// ---------------------------------------------------------------- ready to translate

async function saved(c) {
  asSent = null;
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
    c.unchecked || c.unsure?.length ? el("div", { className: "box" }, el("h2", { textContent: T.unsureTitle }), el("p", { textContent: c.unchecked ? T.uncheckedFile : T.unsureHelp }), el("ul", {}, ...(c.unsure || []).map(w => el("li", { textContent: short(w) })))) : null,
    el("p", { textContent: T.savedText }),
    el("div", { className: "path", textContent: c.masked }),
    el("div", { className: "row" }, button(T.lookSent, "plain", () => lookSent(c)), button(T.showFile, "plain", file(() => send("reveal", { path: c.masked }))), button(T.backToReview, "link", () => review(c.id))),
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

/* One table for everything that the person has to look at in the translation: the original, what stood for it and what
   stands there now. Beside it the page of the translation, where everything can be put right as well. */
let table = null; // { id, r, row, at }
async function returning(id, row) {
  const mine = screen, r = await core("returning", { id }), page = await core("returning_page", { id });
  if (mine !== screen) return;
  asSent = paging = null;
  const list = rowsOf(r);
  table = { id, r, row: (list.find(x => x.id === row) || list[0])?.id, at: 0 };
  const grid = el("div", { className: "review back" }, el("aside", { className: "side" }), el("div", { className: "doc paper-view" }));
  show(3, grid);
  dropped = null;
  const c = pageOfRows(page), drawn = drawAll(c);
  const s = paging = { id, c, drawn: drawn || lineByLine(c), chosen: [], many: false, zoom: 1, n: 1, plain: !drawn, core: { change: "returned_change", edit: "returned_edit", undo: "returned_undo" }, markOf: backMark, marked: showHere, selected: putBubble };
  s.took = async page => {
    const r = await core("returning", { id });
    if (paging !== s) return;
    table.r = r;
    const c = pageOfRows(page), drawn = s.plain ? lineByLine(c) : drawAll(c, s.drawn);
    Object.assign(s, { c, drawn: drawn || lineByLine(c), plain: s.plain || !drawn, chosen: page.items || [] });
    drawTable();
    showPaper(Math.min(s.n, pagesOf(s).count));
  };
  drawTable();
  await goRow(table.row);
}
/* Rows with their other forms: "Ivanov" and "Ivanov's" are written in the same way and checked one by one. */
const rowsOf = r => r.rows.flatMap(x => [x, ...(x.forms || []).map(f => ({ ...f, form: true }))]);
const rowNow = () => rowsOf(table.r).find(x => x.id === table.row);
const placed = p => p && Number.isInteger(p.paragraph);
/* The lines of the page with the places of the table on them, in the shape that a page of the review has. */
function pageOfRows(page) {
  const marks = new Map(), put = (p, x) => { if (placed(p)) marks.set(p.paragraph, [...marks.get(p.paragraph) || [], { ...x, from: p.from, to: p.to }]); };
  for (const x of rowsOf(table.r)) for (const p of x.places) put(p, { row: x.id, kind: x.state === "ready" ? "Ready" : "Check", mock: p.by_hand && !p.found ? x.result : p.shown || x.result });
  for (const x of table.r.look) for (const p of x.places) put(p, { row: x.id, kind: "Look" });
  const paragraphs = page.lines.map(l => {
    const pieces = [];
    let from = 0;
    for (const m of (marks.get(l.i) || []).sort((a, b) => a.from - b.from)) {
      if (m.from < from || m.to > l.text.length) continue;
      if (m.from > from) pieces.push({ text: l.text.slice(from, m.from) });
      pieces.push({ ...m, text: l.text.slice(m.from, m.to) });
      from = m.to;
    }
    if (from < l.text.length) pieces.push({ text: l.text.slice(from) });
    return { i: l.i, pieces };
  });
  return { looks: [], starts: [], ...page, paragraphs };
}
/* A translation that cannot be drawn is shown as its lines, one under another. Everything works there too. */
function lineByLine(c) {
  const where = new Map(c.lines.map(l => [key(l), new Set([0])]));
  const open = (_, scale) => {
    const leaf = el("div", { className: "leaf lines" }, ...c.lines.filter(l => l.text.trim()).map(l => {
      const p = el("p", {}, el("span", { textContent: l.text }));
      Object.assign(p.dataset, { part: l.part, n: l.n });
      return p;
    }));
    return Object.assign(el("div", { className: "leaves" }, leaf), { pictures: [], scale });
  };
  return { sheets: [{ width: 640 }], where, open };
}
function backMark(x, i, inside) {
  const m = el("mark", { className: x.kind, tabIndex: -1, role: "button", title: x.kind === "Look" ? T.backLook : T.backMark }, inside);
  Object.assign(m.dataset, { from: x.from, row: x.row });
  m.addEventListener("click", () => {
    if (String(getSelection())) return;
    const all = x.kind === "Look" ? [] : rowsOf(table.r).find(r => r.id === x.row).places;
    run(() => goRow(x.row, Math.max(0, all.findIndex(p => p.paragraph === i && p.from === x.from)), true));
  });
  return m;
}
/* The place of the row on the page. */
function showHere() {
  const x = rowNow() || table.r.look.find(l => l.id === table.row), p = x?.places[table.at];
  for (const m of document.querySelectorAll(".paper-view mark")) m.classList.toggle("now", placed(p) && m.dataset.row === table.row && +m.dataset.from === p.from && +m.closest("[data-i]").dataset.i === p.paragraph);
}
async function goRow(id, at = 0, stay) {
  if (!table) return;
  if (table.typed && table.typed.row !== id) await storeTyped();
  Object.assign(table, { row: id, at });
  drawTable();
  const x = rowNow() || table.r.look.find(l => l.id === id), p = x?.places[at];
  // Of a value that is not in the translation the person sees where it could be: by the order of the text.
  const line = placed(p) ? p.paragraph : p?.near;
  if (Number.isInteger(line) && paging.c.lines[line]) paging.goTo ? paging.goTo(line) : showPaper(pageOf(paging, line));
  else if (!paging.goTo) showPaper(1);
  showHere();
  const m = document.querySelector(".paper-view mark.now") || Number.isInteger(line) && [...document.querySelectorAll(LINE(line))].find(inSight);
  if (m && !stay) m.scrollIntoView({ block: "center" });
  for (const e of [".back tr.detail", ".back tr.now"]) document.querySelector(e)?.scrollIntoView({ block: "nearest" });
}
/* Every answer is the whole list anew. After a row is done the next one in doubt follows. */
async function changeRow(command, args = {}, on) {
  const id = table.id, mine = screen, was = table.row;
  // The other choice of the row was pressed: what was being typed there is given up.
  if (on && table.typed?.row === args.row) table.typed = null;
  const job = queue.then(() => core(command, { id, ...args }));
  queue = job.catch(() => {});
  const r = await job;
  if (mine !== screen || !table) return;
  const before = table.r;
  table.r = r;
  const page = paging.c, list = rowsOf(r), order = rowsOf(before).map(x => x.id), left = on ? list.filter(x => x.state !== "ready") : [];
  const next = left.find(x => order.indexOf(x.id) > order.indexOf(was)) || left[0];
  if (page.firm) {
    // The words of the finished pages have changed as well.
    const c = pageOfRows(await core("returning_page", { id }));
    if (mine !== screen || !table) return;
    const drawn = paging.plain ? null : drawAll(c, paging.drawn);
    Object.assign(paging, { c, drawn: drawn || lineByLine(c), plain: !drawn });
  } else paging.c = pageOfRows({ ...page, paragraphs: undefined });
  await redrawBack(next ? next.id : was);
}
/* Words typed into a row count without its button: whoever goes on to another row or saves must not lose them. If they
   are refused, they stay in the field. */
async function storeTyped() {
  const typed = document.querySelector(".review.back") && table?.typed;
  if (!typed) return;
  table.typed = null;
  if (!typed.text.trim()) { drawTable(); throw T.emptyField; }
  try { await changeRow("returning_change", { row: typed.row, result: typed.text.trim() }); } catch (e) { table.typed = typed; throw e; }
}
/* A change of the page ends the steps of the table, so the last step is that of the table while there is one. */
const backUndo = () => table.typed ? (table.typed = null, drawTable()) : table.r.can_undo ? changeRow("returning_undo") : paging.c.undo ? paging.hand.undoPage() : null;
async function redrawBack(row) {
  paging.redraw?.();
  await goRow(row);
}
/* One reason is said, the one that asks for the most care. */
const why = x => {
  const w = ["not_found", "real", "place", "model", "sound", "rules", "by_hand"].find(w => x.why.includes(w)), text = w && T.backWhy[w];
  return typeof text === "object" ? text[x.kind] || text.any : text;
};
/* Other forms of a name that are written by the same rule: whoever agrees with the name agrees with them. */
const followers = x => (x.forms || []).filter(f => f.state === "check" && !f.other && f.why.every(w => ["sound", "rules"].includes(w)));
const cut = (text, n) => text.length > n ? `…${text.slice(-n)}` : text, cutEnd = (text, n) => text.length > n ? `${text.slice(0, n)}…` : text;
function drawTable() {
  const { r, id } = table, list = rowsOf(r), aside = document.querySelector(".back .side"), old = aside.querySelector(".scroll"), top = old?.scrollTop || 0;
  const body = el("tbody"), group = { missing: r.counts.missing, check: r.counts.check, ready: r.counts.ready };
  let state = null;
  for (const x of list) {
    const worst = ["missing", "check", "ready"].find(s => [x, ...x.forms || []].some(f => f.state === s));
    if (!x.form && worst !== state) { state = worst; body.append(el("tr", { className: `group ${state}` }, el("th", { colSpan: 3, textContent: T.backGroup[state](group[state]) }))); }
    const tr = el("tr", { className: `${x.state}${x.form ? " form" : ""}${x.id === table.row ? " now" : ""}`, tabIndex: 0 },
      el("td", { textContent: x.original }), el("td", { className: "soft", textContent: x.stand_in }), el("td", {}, el("b", { textContent: x.state === "missing" ? T.backNone : x.result })));
    tr.setAttribute("aria-expanded", String(x.id === table.row));
    const open = () => run(() => goRow(x.id));
    tr.addEventListener("click", open);
    tr.addEventListener("keydown", e => {
      if (e.target !== tr) return;
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(); }
      const to = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (to) { e.preventDefault(); const all = [...body.querySelectorAll("tr[tabindex]")]; all[all.indexOf(tr) + to]?.focus(); }
    });
    body.append(tr);
    if (x.id === table.row) body.append(rowDetails(x));
  }
  const more = [];
  if (r.look.length) more.push(el("h3", { textContent: T.backLookTitle(r.look.length) }), el("p", { textContent: T.backLookHelp }), el("div", { className: "row words" }, ...r.look.map(w => { return button(w.word, w.id === table.row ? "big" : "plain", () => goRow(w.id)); })),
    r.look.some(w => w.id === table.row) ? button(T.backOrdinary, "plain", () => changeRow("returning_accept", { row: table.row }, true)) : null);
  const box = (title, help, words) => words.length && more.push(el("details", {}, el("summary", { textContent: title }), el("p", { textContent: help }), el("ul", {}, ...words.map(w => el("li", { textContent: short(w) })))));
  box(T.untranslatedTitle(r.untranslated.length), T.untranslatedHelp, r.untranslated);
  box(T.addedTitle(r.added.length), T.addedHelp, r.added);
  const scroll = el("div", { className: "scroll" }, el("h1", { textContent: T.backTitle }), el("p", { textContent: list.length ? T.backHelp : T.noRows }),
    list.length ? el("table", {}, el("thead", {}, el("tr", {}, ...T.backHeads.map(textContent => el("th", { textContent })))), body) : null, ...more.filter(Boolean),
    el("p", {}, button(T.toFile, "link", async () => { const { cases } = await core("home"), c = cases.find(c => c.id === id); await (c && c.masked ? saved(c) : home()); })));
  aside.replaceChildren(el("div", { className: "end" }, ...r.counts.missing + r.counts.check ? [el("p", { textContent: T.backCount(r.counts.missing + r.counts.check) })] : [], button(T.backSave, "big", () => finish(false))), scroll);
  scroll.scrollTop = top;
  paging?.hand?.frame();
}
/* The opened row: the place in the original and in the translation, and everything that can be done about it. */
function rowDetails(x) {
  const p = x.places[table.at] || x.places[0], found = placed(p), rows = [];
  const say = why(x);
  if (say) rows.push(el("p", { className: "why", textContent: say }));
  if (p) rows.push(el("p", {}, el("span", { className: "soft", textContent: T.backOriginal }), cut(p.source_before, 60), el("b", { textContent: x.original }), cutEnd(p.source_after, 60)));
  if (found) rows.push(el("p", {}, el("span", { className: "soft", textContent: T.backTranslation }), cut(p.before, 60), el("b", { textContent: p.shown || x.result }), cutEnd(p.after, 60)));
  else rows.push(el("p", { className: "why", textContent: T.backPoint }));
  const n = x.places.length;
  if (n > 1) {
    const to = k => { const b = button(k < table.at ? "←" : "→", "plain", () => goRow(x.id, k)); b.ariaLabel = k < table.at ? T.backBefore : T.backAfter; b.disabled = k < 0 || k >= n; return b; };
    rows.push(el("div", { className: "row" }, to(table.at - 1), el("span", { textContent: T.backPlace(table.at + 1, n) }), to(table.at + 1)));
  }
  if (x.other) rows.push(el("p", { textContent: T.backDiffer }), el("div", { className: "row" }, ...[x.result, x.other].map(text => button(text, "plain", () => text === x.result ? changeRow("returning_accept", { row: x.id }, true) : changeRow("returning_change", { row: x.id, result: text }, true)))));
  const input = el("input", { value: table.typed?.row === x.id ? table.typed.text : x.result, "aria-label": `${T.inTranslation}: ${x.original}`, spellcheck: false, autocomplete: "off" });
  const store = button(T.backStore, "plain", async () => {
    const text = input.value.trim(), kept = table.typed;
    if (!text) return storeTyped();
    table.typed = null;
    try { await changeRow("returning_change", { row: x.id, result: text }, x.state === "check"); } catch (e) { table.typed = kept; throw e; }
  });
  const follow = followers(x);
  const right = x.state === "check" && !x.other ? button(T.backRight, "big", () => changeRow("returning_accept", { row: x.id, with: follow.map(f => f.id) }, true)) : null;
  const typed = () => {
    table.typed = input.value.trim() === x.result ? null : { row: x.id, text: input.value };
    paging?.hand?.frame();
    store.disabled = !table.typed; store.className = store.disabled ? "plain" : "big"; if (right) right.hidden = !store.disabled;
  };
  input.addEventListener("input", typed);
  input.addEventListener("keydown", e => { e.stopPropagation(); if (e.key === "Enter" && !store.disabled) store.click(); });
  typed();
  const write = [el("label", {}, el("span", { className: "soft", textContent: T.backInput }), input), el("div", { className: "row" }, right, store, p?.by_hand ? button(T.backTake, "link", () => changeRow("returning_take", { row: x.id, paragraph: p.paragraph, from: p.from })) : null)];
  if (right && follow.length) write.push(el("p", { className: "soft", textContent: T.backFollow(follow.length) }));
  // The place comes first; how it is written may be changed after that.
  rows.push(...x.state === "missing" ? [el("details", {}, el("summary", { textContent: T.backOther }), ...write)] : write);
  return el("tr", { className: `detail ${x.state}` }, el("td", { colSpan: 3 }, ...rows));
}
/* Words of the translation were selected, or one was pressed while a value has no place: the value goes there. */
function putBubble(range, parts) {
  const x = rowNow(), at = parts[0];
  if (!x || parts.length > 1) return;
  const words = paging.c.lines[at.paragraph].text.slice(at.from, at.to);
  bubble(range.getBoundingClientRect(), el("p", { className: "real" }, T.backPut(words), el("b", { textContent: x.result })), el("div", { className: "row" },
    button(T.backPutYes, "big", () => { closeBubble(); getSelection().removeAllRanges(); return changeRow("returning_put", { row: x.id, ...at }, true); }),
    button(T.fix, "plain", () => { closeBubble(); getSelection().removeAllRanges(); paging.hand.writeLine(at.paragraph); })));
}
// Where the mouse went down: choosing the line may shift the page before it is let go.
let pointed = null;
document.addEventListener("pointerdown", e => {
  pointed = null;
  if (e.button || !table || !paging?.core || rowNow()?.state !== "missing" || e.target.closest("mark, .over, .give")) return;
  const p = e.target.closest(".side-two [data-i]"), at = p && document.caretRangeFromPoint?.(e.clientX, e.clientY), spot = at && p.spots?.find(o => o.node === at.startContainer);
  if (spot && !spot.whole) pointed = { p, i: spot.at + at.startOffset };
}, true);
document.addEventListener("click", e => {
  if (!pointed || !paging?.core || !getSelection().isCollapsed || !e.target.closest(".side-two") || !pointed.p.isConnected) return;
  const { p } = pointed;
  const text = paging.c.lines[p.dataset.i].text, letter = /[\p{L}\p{N}\p{M}'’-]/u;
  let from = pointed.i, to = from;
  while (from > 0 && letter.test(text[from - 1])) from--;
  while (to < text.length && letter.test(text[to])) to++;
  if (from === to) return;
  const range = document.createRange();
  const edge = (i, set) => { const o = p.spots.findLast(o => !o.whole && o.at <= i); if (o) set.call(range, o.node, Math.min(i - o.at, o.node.length)); };
  edge(from, range.setStart); edge(to, range.setEnd);
  getSelection().removeAllRanges();
  getSelection().addRange(range);
  putBubble(range, [{ paragraph: +p.dataset.i, from, to }]);
});
async function finish(seen) {
  const mine = screen, id = table.id;
  await queue;
  await storeText();
  const r = await busy(T.finishing, () => core("finish", { id, seen }), () => core("finish_percent"));
  if (mine !== screen) return;
  if (r.path) return done(r, id);
  table.r = r.returning || await core("returning", { id });
  if (mine !== screen) return;
  drawTable();
  const { missing, check, look } = table.r.counts, first = () => goRow(rowsOf(table.r).find(x => x.state !== "ready")?.id || table.r.look[0]?.id);
  notice([missing && T.backLeftMissing(missing), look && T.backLeftLook(look), check && T.backLeftCheck(check)].filter(Boolean).join(" "), [T.backLeftShow, "big", first], [T.backLeftSave, "plain", () => finish(true)]);
}
const short = text => text.length > 200 ? `${text.slice(0, 200)}…` : text;
function done(r, id) {
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.doneTitle }), el("p", { textContent: T.doneText }), el("div", { className: "path", textContent: r.path }),
    r.frame ? null : el("p", { className: "soft", textContent: T.notFrame }),
    r.tight.length ? el("div", { className: "box" }, el("h2", { textContent: T.tightTitle(r.tight.length) }), el("p", { textContent: T.tightHelp }), el("ul", {}, ...r.tight.map(t => el("li", {}, el("b", { textContent: T.tightPage(t.page) }), short(t.text))))) : null,
    el("div", { className: "row stick" }, button(T.openWord, "big", () => send("open_file", { path: r.path })), button(T.showFile, "plain", () => send("reveal", { path: r.path })), button(T.backToTable, "plain", () => returning(id)), button(T.again, "link", home))));
  dropped = null;
}

// ----------------------------------------------------------------

async function start() {
  // The window may have been reloaded while the core was working.
  const s = await core("status");
  let step = 0;
  try { step = Number(sessionStorage.getItem("work")); } catch { /* a document, most likely */ }
  await (s.state === "working" ? progress(step, step ? returning : review, home) : home());
}
$("home").addEventListener("click", () => run(async () => {
  await storeText();
  const s = await core("status");
  if (s.state === "working" && !document.querySelector(".bar")) return start();
  // Leaving would hide the work, and the next document would be refused.
  if (s.state === "working" && !stopping) return notice(T.stopAsk, [T.keepOn, "big", () => {}], [T.stopYes, "plain", () => { const b = $("halt"); if (b) b.click(); }]);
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

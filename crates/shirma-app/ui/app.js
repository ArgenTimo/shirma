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
  const { cases, last, full } = await core("home");
  const state = c => T.state[c.agreed ? "agreed" : ["reading", "compare", "returned", "rework"].includes(c.state) || c.masked ? c.state : "review"];
  const about = c => c.light ? T.light : c.state === "reading" && c.pages ? T.readPages(c.page, c.pages) : `${state(c)}, ${new Date(c.created * 1000).toLocaleDateString("ru")}`;
  const stage = c => c.agreed ? "agreed" : c.state;
  const list = cases.map(c => el("li", {},
    el("span", { className: "name", textContent: c.title }),
    el("span", { className: "state", textContent: about(c) }),
    c.light ? button(T.openDone, "plain", () => send("open_file", { path: c.finished })) : button(["reading", "compare", "rework"].includes(c.state) ? T.goOn : T.openCase, "plain", () => goOn(c)),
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
    stopped ? el("section", { className: "go" }, el("div", {}, el("h2", { textContent: T.goOnTitle }), el("p", { className: "name", textContent: stopped.title }), el("p", { className: "soft", textContent: T.goOnText[stage(stopped)] })), button(T.goOn, "big", () => goOn(stopped))) : null,
    el("h1", { textContent: T.start }),
    el("div", { className: "two" },
      el("section", { className: "card" }, el("h2", { textContent: T.hideTitle }), el("p", { textContent: T.hideText }), button(T.hideButton, "big", () => pick(openDocument))),
      el("section", { className: "card" }, el("h2", { textContent: T.backTitle }), el("p", { textContent: T.backText }), button(T.backButton, "big", () => pick(openTranslation)))),
    el("p", { className: "soft" }, T.drop + " " + T.paste + " ", button(T.pasteLink, "link", () => paste())),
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
  if (c.state === "returned") { await core("resume", { id: c.id }); return progress(3, spellings, home); }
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
  const mine = screen, c = await core("compare", { id });
  if (mine !== screen) return;
  const under = el("div", { className: "under" });
  document.body.append(under);
  let drawn;
  try { drawn = Sheets.lay(c.parts, under); } catch { /* seen below */ } finally { under.remove(); }
  // A document that cannot be drawn must not stand in the way: the search and the review work without the picture.
  if (!drawn) { await core("compare_agreed", { id }); return choice(id, c.own, true); }
  const page = Math.min(Math.max(1, c.page), c.pages), good = new Set(c.good), sheetOf = i => Math.min(...drawn.where.get(key(c.lines[i])) || [Infinity]);
  /* The sheets that hold a page of the original. As a rule there are as many sheets as pages. */
  const sheets = n => {
    if (drawn.sheets.length === c.pages) return [n - 1];
    const last = drawn.sheets.length - 1, begin = k => Math.min(last, c.starts[k - 1] < c.lines.length ? sheetOf(c.starts[k - 1]) : last);
    const from = n === 1 ? 0 : begin(n), to = n === c.pages ? last : Math.max(from, begin(n + 1) - 1);
    return Array.from({ length: to - from + 1 }, (_, k) => from + k);
  };
  comparing = { id, c, drawn, page, good, sheets, zoom: comparing?.id === id ? comparing.zoom : 1 };
  await showPage(page);
}
let comparing = null;
const key = line => line && `${line.part} ${line.n}`;
const ZOOMS = [1, 1.4, 2, 2.8];

async function showPage(n) {
  const s = comparing, { id, c, good } = s, mine = screen;
  if (n !== c.page) await core("compare_page", { id, page: n });
  if (mine !== screen) return;
  s.page = c.page = n;
  const nums = s.sheets(n), left = el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.yours }), right = el("div", { className: "view", tabIndex: 0, role: "region", "aria-label": T.inWord });
  const shot = el("div", { className: "shot" }), img = el("img", { alt: T.yours }), spot = el("i", { className: "spot", hidden: true });
  shot.append(img, spot);
  left.append(shot);
  const go = (text, k) => { const b = button(text, "plain", () => showPage(k)); b.disabled = k < 1 || k > c.pages; return b; };
  const zoom = by => { const k = Math.min(Math.max(ZOOMS.indexOf(s.zoom) + by, 0), ZOOMS.length - 1); s.zoom = ZOOMS[k]; fit(); };
  const smaller = button(T.smaller, "plain", () => zoom(-1)), larger = button(T.larger, "plain", () => zoom(1));
  const notes = el("div", { className: "notes" });
  const say = text => notes.append(el("p", { textContent: text }));
  if (c.poor.includes(n)) say(T.poorPage);
  if (nums.length > 1) say(T.manySheets(nums.length));
  if (c.own) notes.append(el("p", {}, `${T.reworkedPages} `, reworkBack(id)));
  const next = async () => {
    await core("compare_page", { id, page: n, good: true });
    good.add(n);
    if (mine + 1 !== screen) return;
    await (n < c.pages ? showPage(n + 1) : begin());
  };
  const begin = async () => { await core("compare_agreed", { id }); if (here === screen) choice(id, c.own); };
  const rest = async () => {
    const unseen = c.pages - new Set([...good, n]).size;
    if (!unseen) return begin();
    notice(T.restAsk(unseen), [T.restNo, "big", () => {}], [T.restYes, "plain", begin]);
  };
  const turn = by => async () => { await core("turn", { id, page: n, by }); await progress(0, review, () => review(id)); };
  const wrong = () => notice(T.wrongAsk, [T.wrongText, "big", () => fixPage(n)],
    ...c.seen.includes(n) && !c.own ? [[T.wrongTurn, "plain", () => notice(T.turnAsk, [T.turnRight, "plain", turn(1)], [T.turnOver, "plain", turn(2)], [T.turnLeft, "plain", turn(3)], [T.wrongBack, "plain", () => {}])]] : [],
    [T.wrongKeep, "plain", next], [T.wrongBack, "plain", () => {}]);
  const yes = button(T.allGood, "big", next);
  const all = c.pages > 1 ? button(T.allGoodRest, "plain", rest) : null;
  show(1, el("div", { className: "compare" },
    el("div", { className: "bar-top" }, el("div", {}, el("h1", { textContent: T.compareTitle }), el("p", { className: "soft", textContent: T.compareHelp })),
      el("div", { className: "row" }, go(T.compareBack, n - 1), el("b", { className: "count", "aria-live": "polite" }, T.comparePage(n, c.pages), good.has(n) ? el("span", { textContent: `✓ ${T.pageGood}` }) : null), go(T.compareNext, n + 1), smaller, larger)),
    el("section", { className: "side-one" }, el("h2", { textContent: T.yours }), left), el("section", { className: "side-two" }, el("h2", { textContent: T.inWord }), right),
    notes, el("div", { className: "row stick" }, yes, button(T.notGood, "plain", wrong), button(T.rework, "plain", () => rework(id)), all)));
  dropped = null;
  const here = screen;

  /* Both sheets are as wide as their windows, times the zoom, and stay at the same place. */
  const fit = () => {
    const share = v => { const h = v.scrollHeight - v.clientHeight, w = v.scrollWidth - v.clientWidth; return [h > 0 ? v.scrollTop / h : 0, w > 0 ? v.scrollLeft / w : 0]; }, was = share(right);
    smaller.disabled = s.zoom === ZOOMS[0];
    larger.disabled = s.zoom === ZOOMS.at(-1);
    shot.style.width = `${100 * s.zoom}%`;
    const boxes = nums.map(k => { const b = s.drawn.open(k, Math.max(100, right.clientWidth - 2) * s.zoom / s.drawn.sheets[k].width); mark(b, k); return b; });
    right.replaceChildren(...boxes);
    for (const v of [left, right]) v.scrollTo((v.scrollWidth - v.clientWidth) * was[1], (v.scrollHeight - v.clientHeight) * was[0]);
  };
  const unclear = new Set(c.lines.filter(l => c.unclear.some(([a, b]) => l.i >= a && l.i < b)).map(key));
  const pictures = new Set();
  const mark = (box, k) => {
    for (const p of box.querySelectorAll("p")) if (unclear.has(`${p.dataset.part} ${p.dataset.n}`) && p.textContent.trim()) { p.classList.add("doubtful"); p.title = T.shaky; }
    for (const i of box.pictures) {
      const name = `${i.dataset.part} ${i.dataset.link}`;
      pictures.add(name);
      i.classList.add("kept");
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
  // Notes take room from the pages, so they come first.
  fit();
  if (pictures.size) { say(T.keptPictures(pictures.size)); fit(); }
  let wide = right.clientWidth;
  const watch = new ResizeObserver(() => {
    if (here !== screen) return watch.disconnect();
    if (Math.abs(right.clientWidth - wide) > 1) { wide = right.clientWidth; fit(); }
  });
  watch.observe(right);
  yes.focus({ preventScroll: true });
  const src = await core("sheet", { id, page: n }).catch(() => null);
  if (here !== screen) return;
  if (src) img.src = src; else shot.replaceChildren(el("p", { className: "none", textContent: T.noOriginal }));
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
  const s = comparing, { id, c } = s, nums = new Set(s.sheets(n)), mine = screen + 1;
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
let queue = Promise.resolve(); // decisions go to the core one after another
async function review(id) {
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
    const r = await core(command, { id, ...args });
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

/* The paragraph at the top of the window is remembered by its number, so that the person comes back to it. */
function rememberPlace() {
  const doc = document.querySelector(".doc");
  if (!doc || !current) return;
  const top = doc.getBoundingClientRect().top, line = [...document.querySelector(".sheet").children].find(p => p.getBoundingClientRect().bottom > top + 1);
  try {
    if (!line || line === line.parentElement.firstElementChild) localStorage.removeItem("place");
    else localStorage.setItem("place", JSON.stringify([current.id, +line.dataset.i]));
  } catch { /* the document opens at its beginning */ }
}
async function returnTo(id) {
  let place = null;
  try { place = JSON.parse(localStorage.getItem("place")); } catch { /* from the beginning */ }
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
    const m = el("mark", { className: x.open ? `${x.kind} open` : x.kind, textContent: x.text, tabIndex: x.open ? -1 : 0, title: x.open ? `${T.kinds[x.kind]}. ${T.shown}` : T.kinds[x.kind] });
    m.setAttribute("role", "button");
    m.dataset.from = x.from;
    const at = { paragraph: p.i, from: x.from };
    const open = () => markBubble(m, x, at);
    m.addEventListener("click", () => { if (!String(getSelection())) open(); });
    m.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(); } });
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
    if (!x.kind || x.kind === "Doubt" || x.open) continue;
    const kind = GROUP[x.kind] || x.kind;
    if (!groups.has(kind)) groups.set(kind, new Map());
    const g = groups.get(kind), key = x.text.toLowerCase();
    if (!g.has(key)) g.set(key, { text: x.text, at: { paragraph: p.i, from: x.from } });
  }
  const side = el("div", { className: "scroll" });
  if (r.doubts) side.append(el("div", { className: "box" }, el("h2", { textContent: T.doubts(r.doubts) }), el("p", { textContent: T.doubtsHelp }), doubtWords(sheet), el("div", { className: "row" }, button(T.hideAll, "plain", () => decide("hide_all")), button(T.keepAll, "plain", () => decide("keep_all")), button(T.next, "link", nextDoubt))));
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
      return el("li", {}, el("span", { textContent: x.text }), b);
    })));
  }
  const back = button(T.undo, "plain", undo);
  back.disabled = !r.undo;
  const end = el("div", { className: "end" }, back, button(T.save, "big", save));
  // Save comes before the document in the Tab order: hundreds of marked words would stand in the way.
  const aside = el("aside", { className: "side" }, end, side);
  [...aside.querySelectorAll("button")].forEach(b => { b.dataset.key = b.getAttribute("aria-label") || b.textContent; });
  aside.inert = !!document.querySelector(".pane");
  if (drawn) document.querySelector(".side").replaceWith(aside);
  else show(1, el("div", { className: "review" }, aside, page(sheet)));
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

// ---------------------------------------------------------------- correcting the text

let editing = null; // the paragraph being corrected: its number, the field and the text before
async function editText(i) {
  closeBubble();
  await queue;
  await storeText();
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
  document.querySelector(".sheet").focus({ preventScroll: true });
}

/* The mark at this place, or the next one after it. */
function markAt({ paragraph, from }) {
  const line = document.querySelector(`.sheet p[data-i="${paragraph}"]`);
  return line && [...line.querySelectorAll("mark")].find(m => +m.dataset.from >= from);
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
  if (!s.leaks) return saved({ id, masked: s.path, from: s.lang, unsure: s.unsure, unchecked: s.unchecked });
  leaks = new Set(s.leaks);
  const r = await core("review", { id });
  if (mine !== screen) return;
  drawReview(r);
  if (s.asked) return askDoubts(T.leaksAsk(s.asked));
  if (!s.leaks.length) return notice(T.leaksHidden);
  const first = () => document.querySelector("p.leak")?.scrollIntoView({ block: "center" });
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

const canFix = i => !current.paragraphs.find(p => p.i === i).fixed;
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
    ? [button(T.hideIt, "big", () => decide("hide", { ...at, to: at.from + x.text.length })), button(T.keepIt, "plain", () => decide("keep", at))]
    : x.open ? [button(T.hideIt, "big", () => decide("hide", { ...at, to: at.from + x.text.length }))]
    : [button(T.showIt, "big", () => decide("show", at))];
  if (canFix(at.paragraph)) buttons.push(button(T.fix, "plain", () => editText(at.paragraph)));
  bubble(m.getBoundingClientRect(), el("div", { className: "row" }, ...buttons), el("p", { textContent: T.everywhere }));
  $("bubble").querySelector("button").focus();
}
/* The selected part of every paragraph the selection touches. */
function selected(range) {
  const parts = [];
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
  if (!s.rangeCount || s.isCollapsed || !document.querySelector(".sheet") || editing && editing.area === document.activeElement) return;
  const range = s.getRangeAt(0), parts = selected(range);
  if (!parts.length) return;
  const all = command => () => {
    s.removeAllRanges();
    handled = parts[0];
    return decide(command, parts.length > 1 || command === "show" ? { parts } : parts[0]);
  };
  const open = button(T.showIt, "big", all("show"));
  open.disabled = ![...document.querySelectorAll(".sheet mark:not(.open)")].some(m => range.intersectsNode(m));
  const row = el("div", { className: "row" }, button(T.hideIt, "big", all("hide")), open);
  if (parts.length === 1 && canFix(parts[0].paragraph)) row.append(button(T.fix, "plain", () => editText(parts[0].paragraph)));
  bubble(range.getBoundingClientRect(), row, el("p", { textContent: T.everywhere }));
}
let selecting = false;
document.addEventListener("mousedown", e => {
  if (!$("bubble").contains(e.target)) closeBubble();
  selecting = !!e.target.closest(".doc") && !e.target.closest(".edit, button");
});
// The button may be let go outside the page.
document.addEventListener("mouseup", () => { if (selecting) setTimeout(selectionBubble, 0); selecting = false; });
document.addEventListener("keyup", e => { if ((e.shiftKey || e.key === "Shift") && document.querySelector(".sheet") && $("notice").hidden) selectionBubble(); });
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
  const finish = async (id, seen) => {
    await finishing();
    const mine = screen, r = await busy(T.finishing, () => core("finish", { id, seen: seen === true }), () => core("finish_percent"));
    if (mine === screen) done(r, () => finish(id, true), () => spellings(id));
  };
  show(3, el("div", { className: "page" },
    el("h1", { textContent: T.spellTitle }), el("p", { textContent: rows.length ? T.spellHelp : T.noRows }),
    rows.length ? el("table", {}, el("thead", {}, el("tr", {}, el("th", { textContent: T.original }), el("th", { textContent: T.inTranslation }))), el("tbody", {}, ...rows.map(r => r[1]))) : null,
    el("div", { className: "row stick" }, button(T.finish, "big", () => finish(s.id)), button(T.toFile, "link", async () => { const { cases } = await core("home"), c = cases.find(c => c.id === s.id); await (c && c.masked ? saved(c) : home()); }), button(T.back, "plain", home))));
  dropped = null;
}
const short = text => text.length > 200 ? `${text.slice(0, 200)}…` : text;
/* Without a path the file is not saved yet: the person sees first which invented data has stayed. */
/* Without a path the file is not written yet: the person sees the places first and may go back to the table. */
function done(r, saveSeen, back) {
  const list = (title, help, items) => el("div", { className: "box" }, el("h2", { textContent: title }), el("p", { textContent: help }), el("ul", {}, ...items));
  const place = m => el("li", {}, el("b", { textContent: m.text }), ` (${T.mockWas} «${m.mock}»). ${T.near}: «…${m.near}…»`);
  show(3, el("div", { className: "page" },
    el("h1", { textContent: r.path ? T.doneTitle : T.seenFirst }), el("p", { textContent: r.path ? T.doneText : T.seenFirstText }),
    r.path ? el("div", { className: "path", textContent: r.path }) : null,
    r.frame ? null : el("p", { className: "soft", textContent: T.notFrame }),
    r.real.length ? list(T.realTitle(r.real.length), T.realHelp, r.real.map(place)) : null,
    r.missing.length ? list(T.missingTitle(r.missing.length), T.missingHelp, r.missing.map(place)) : null,
    r.leftovers.length ? list(T.leftTitle, T.leftHelp, r.leftovers.map(w => el("li", {}, el("b", { textContent: w })))) : null,
    r.guessed.length ? list(T.guessedTitle(r.guessed.length), T.guessedHelp, r.guessed.map(place)) : null,
    r.untranslated.length ? list(T.untranslatedTitle(r.untranslated.length), T.untranslatedHelp, r.untranslated.map(w => el("li", { textContent: short(w) }))) : null,
    r.added.length ? list(T.addedTitle(r.added.length), T.addedHelp, r.added.map(w => el("li", { textContent: short(w) }))) : null,
    !r.path ? el("div", { className: "row stick" }, button(T.saveSeen, "big", saveSeen), button(T.backToTable, "plain", back)) : el("div", { className: "row stick" }, button(T.openWord, "big", () => send("open_file", { path: r.path })), button(T.showFile, "plain", () => send("reveal", { path: r.path })), button(T.again, "link", home))));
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

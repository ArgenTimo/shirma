"""Shared by the Windows checks: the real window, its processes, documents, the screen."""
import ctypes, json, os, pathlib, re, subprocess, sys, time, traceback

ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))  # real pixels
import psutil, pywintypes, win32con, win32gui, win32process
from docx import Document
from PIL import ImageGrab
from win32com.shell import shell


def folder(known):
    """A folder of this user, wherever Windows keeps it, even if it does not exist yet."""
    return pathlib.Path(shell.SHGetKnownFolderPath(pywintypes.IID(known), 0x4000, None))


local = folder("{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}")
desktop = folder("{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}")
documents = folder("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}")
downloads = folder("{374DE290-123F-4565-9164-39C4925E467B}")
app = local / "Programs/Shirma/shirma.exe"
data = local / "app.shirma.desktop"
shots = pathlib.Path("shots")
shots.mkdir(exist_ok=True)
SECRETS = ["Ковалевич", "Мельников", "2847561", "Барыкина", "BY86AKBB"]
started = time.time()
failures = []


def say(*a):
    print(f"[{time.time() - started:5.0f} s]", *a, flush=True)


def screen(name):
    try:
        ImageGrab.grab().save(shots / f"{name}.png")
    except OSError as e:
        say("no picture of the screen:", e)


def check(name, action):
    """One scenario: a failure is recorded and the next one still runs."""
    try:
        result = action()
        skipped = isinstance(result, str) and result.startswith("not checked")
        say("SKIP" if skipped else "OK  ", name, "" if result is None else f"| {result}")
    except BaseException as e:
        failures.append(name)
        say("FAIL", name, "|", type(e).__name__, str(e)[:700])
        print("".join(traceback.format_tb(e.__traceback__)[-2:]), flush=True)
        screen("fail-" + "".join(c if c.isalnum() else "-" for c in name)[:60])


def finish():
    say("failed:", failures or "nothing")
    sys.exit(1 if failures else 0)


def until(what, limit=30, step=0.3):
    end = time.time() + limit
    while time.time() < end:
        value = what()
        if value:
            return value
        time.sleep(step)
    return None


def running(*names):
    names = names or ("shirma.exe", "llama-server.exe")
    return [p for p in psutil.process_iter(["name", "pid"]) if (p.info["name"] or "").lower() in names]


def windows(pid=None):
    """Visible top-level windows: handle, process, title."""
    found = []

    def one(h, _):
        if win32gui.IsWindowVisible(h) and win32gui.GetWindowText(h):
            owner = win32process.GetWindowThreadProcessId(h)[1]
            if pid is None or owner == pid:
                found.append((h, owner, win32gui.GetWindowText(h)))
    win32gui.EnumWindows(one, None)
    return found


def texts_of(handle):
    """Everything written in a system window."""
    lines = [win32gui.GetWindowText(handle)]
    try:
        win32gui.EnumChildWindows(handle, lambda h, _: lines.append(win32gui.GetWindowText(h)), None)
    except win32gui.error:
        pass
    if len([x for x in lines if x.strip()]) < 3:
        try:
            from pywinauto import Desktop
            lines += [c.window_text() for c in Desktop(backend="uia").window(handle=handle).descendants()]
        except Exception as e:
            lines.append(f"({type(e).__name__})")
    return " / ".join(dict.fromkeys(x.strip() for x in lines if x.strip()))


def main_window():
    for p in running("shirma.exe"):
        for h, _, title in windows(p.pid):
            if win32gui.GetClassName(h) != "#32770":
                return h
    return None


def connect(p, limit=90):
    """Waits for the window and takes hold of its page."""
    end = time.time() + limit
    while time.time() < end:
        try:
            b = p.chromium.connect_over_cdp("http://127.0.0.1:9222", timeout=3000)
            page = b.contexts[0].pages[0]
            page.wait_for_selector(".card", timeout=5000)
            return page
        except Exception:
            time.sleep(1)
    screen("no-window")
    raise AssertionError(f"the window did not open; windows: {[(t, texts_of(h)) for h, _, t in windows()]}")


def launch(p, limit=90):
    subprocess.Popen([str(app)], cwd=str(app.parent))
    return connect(p, limit)


def close():
    """As a person does: the cross in the corner. Returns what is left of the program."""
    h = main_window()
    if h:
        win32gui.PostMessage(h, win32con.WM_CLOSE, 0, 0)
    until(lambda: not running(), 15)
    return [x.info["name"] for x in running()]


def stop():
    """Ends everything that is left, to begin the next scenario from a clean place."""
    for x in running():
        try:
            x.kill()
        except psutil.Error:
            pass
    until(lambda: not running(), 15)
    time.sleep(1)


def button(g, key):
    """A button by its key in the localisation dictionary."""
    # The panel with the news has a button with the same word as a message.
    root = g.locator("#notice") if key == "close" else g
    return root.get_by_role("button", name=g.evaluate(f"T.{key}"), exact=True)


def text(path):
    d = Document(path)
    cells = [c.text for t in d.tables for r in t.rows for c in r.cells]
    return "\n".join([x.text for x in d.paragraphs] + cells)


def go_on(g):
    """The button of the card "You stopped here"."""
    g.locator(".go button").first.click()


def open_case(g):
    """The next step of the first document in the list."""
    g.locator(".cases li").first.locator("button").first.click()


def words(g):
    """The text of the document under review, all pages of it."""
    return g.evaluate("current.lines.map(l => l.text).join('\\n')")


def count(g, what):
    """How many places are hidden, doubtful or unchecked, on all pages."""
    test = {
        "hidden": "p.pieces.filter(x => x.kind && x.kind !== 'Doubt' && !x.open).length",
        "doubts": "p.pieces.filter(x => x.kind === 'Doubt').length",
        "unchecked": "(p.unchecked ? 1 : 0)",
    }[what]
    return g.evaluate(f"current.paragraphs.reduce((n, p) => n + {test}, 0)")


def begin(g, path):
    g.evaluate("p => { run(() => openDocument(p)) }", str(path))


def correct(g):
    """Deletes a paragraph on the page by its button and takes that back."""
    text = lambda: g.locator(".side-two .leaf").first.inner_text()
    before = text()
    g.locator(".side-two .leaf p").filter(has_text="а").nth(2).click()
    button(g, "shapeDelete").click()
    assert until(lambda: len(text()) < len(before)), "the paragraph was not deleted"
    assert until(lambda: button(g, "shapeUndo").is_enabled()), "the change cannot be taken back"
    button(g, "shapeUndo").click()
    assert until(lambda: text() == before), "the paragraph did not come back"
    say("a paragraph deleted and taken back")


def compare(g, shot=None):
    """The pages of a PDF or a scan next to the Word document: looks at each one and agrees. Returns how many."""
    pages = g.evaluate("comparing.c.pages")
    for n in range(1, pages + 1):
        shown = f"comparing.c.page === {n} && document.querySelector('.shot img')?.naturalWidth > 0"
        assert until(lambda: g.evaluate(shown), 60), f"page {n} is not shown"
        assert g.locator(".leaf p").count(), f"page {n} is empty"
        drawn = "[...document.querySelectorAll('.leaf .kept')].every(i => i.naturalWidth > 0)"
        assert until(lambda: g.evaluate(drawn), 30), f"pictures of page {n} are not shown"
        if shot:
            g.screenshot(path=shots / f"{shot}-compare-{n}.png")
        if n == 1:
            correct(g)
        button(g, "allGood").click()
    return pages


def as_word(g, expect, shot=None):
    """On the screen of the choice: takes the Word file with the real data, then comes back to the choice."""
    button(g, "choiceWord").click()
    g.wait_for_selector(".path", timeout=60000)
    path = pathlib.Path(g.locator(".path").inner_text().strip())
    said = g.locator("#screen").inner_text()
    if shot:
        g.screenshot(path=shots / f"{shot}-word.png")
    assert g.evaluate("T.realData") in said, "nothing says that the data is real"
    assert "настоящие данные" in path.name, path.name
    have = text(path)
    for value in expect:
        assert value in have, "not in the Word file: " + value
    button(g, "again").click()
    g.wait_for_selector(".go", timeout=60000)
    go_on(g)
    # The start screen has cards too, so wait for this very button.
    assert until(lambda: button(g, "choiceHide").count(), 60), "the document did not return to the choice"
    return path


def read(g, path, shot=None, limit=1200, word=None, asks=False):
    """`word`: words of the document; the Word file is taken on the way and must hold them.
    `asks`: a translation is awaited, so the program must ask first whether this Word file is a new document."""
    begin(g, path)
    if asks:
        g.wait_for_selector("#notice:not([hidden])", timeout=60000)
        said, name = g.locator("#notice p").first.inner_text(), pathlib.Path(path).name
        assert name in said and button(g, "maybeNew").count() == 1, "not the question about a new document: " + said
        button(g, "maybeNew").click()
        assert until(lambda: g.locator("#notice[hidden]").count(), 20), "the question stays"
    g.wait_for_selector(".review, .compare, #notice:not([hidden])", timeout=limit * 1000)
    paper = pathlib.Path(path).suffix.lower() != ".docx"
    if g.locator(".compare").count():
        assert paper, "a Word document must not be compared"
        say("compared pages:", compare(g, shot))
        # Not wait_for_function: it needs eval in the page, and the window forbids it.
        chosen = "!!document.querySelector('.card') && !document.querySelector('.compare')"
        assert until(lambda: g.evaluate(chosen), 60), "the choice after comparing is not shown"
        if word:
            say("Word file:", as_word(g, word, shot).name)
        button(g, "choiceHide").click()
        g.wait_for_selector(".review, #notice:not([hidden])", timeout=limit * 1000)
    else:
        assert not paper or g.locator("#notice:not([hidden])").count(), "the pages were not shown for comparing"
    if shot:
        g.screenshot(path=shots / f"{shot}.png")
    assert g.locator(".review").count(), "message: " + g.locator("#notice p").first.inner_text()
    if g.locator(".sheet").count():
        say("the pages cannot be drawn, the paragraphs are listed")
    return f"hidden {count(g, 'hidden')}, doubts {count(g, 'doubts')}, unchecked {count(g, 'unchecked')}"


def save(g):
    """Saves the file with invented data, hiding everything the program asks about."""
    if button(g, "checked").count():
        button(g, "checked").click()
        time.sleep(1)
    button(g, "save").click()
    for _ in range(6):
        g.wait_for_selector(".path, #notice:not([hidden])", timeout=60000)
        if g.locator(".path").count():
            break
        hide = g.locator("#notice").get_by_role("button", name=g.evaluate("T.hideAll"), exact=True)
        assert hide.count(), "message: " + g.locator("#notice p").first.inner_text()
        hide.click()
        time.sleep(2)
    return g.locator(".path").inner_text().strip()


def table(g, translated, dropped=False):
    """Opens a translation, from its document or dropped on the window, and waits for the table."""
    way = "dropped(p)" if dropped else "openTranslation(p)"
    g.evaluate(f"p => {{ run(() => {way}) }}", str(translated))
    until(lambda: g.locator(".back table").count() or g.locator("#notice:not([hidden])").count(), limit=600)
    assert g.locator(".back table").count(), "message: " + g.locator("#notice p").first.inner_text()


def back(g, translated, dropped=False, shot=None):
    """The file itself stands in for a translation: this checks restoring, not the translator."""
    table(g, translated, dropped)
    if shot:
        g.screenshot(path=shots / f"{shot}-table.png")
    button(g, "backSave").click()
    g.wait_for_selector(".path, #notice:not([hidden])", timeout=60000)
    if not g.locator(".path").count():
        # Rows that nobody has looked at are named once; they do not forbid saving.
        say("asked before saving:", g.locator("#notice p").first.inner_text())
        g.locator("#notice").get_by_role("button", name=g.evaluate("T.backLeftSave"), exact=True).click()
        g.wait_for_selector(".path", timeout=60000)
    return g.locator(".path").inner_text().strip()


def there_and_back(g, path, shot):
    seen = read(g, path, shot)
    masked = save(g)
    left = [s for s in SECRETS if s in text(masked)]
    assert not left, "real data is left in the file"
    final = text(back(g, masked, shot=shot))
    lost = [s for s in SECRETS if s not in final]
    assert not lost, f"did not come back: {lost}"
    g.screenshot(path=shots / f"{shot}-back.png")
    g.evaluate("run(home)")
    g.wait_for_selector(".card")
    return seen


def contract(path, copies=1):
    """The invented contract of the test set as a Word file; many copies make a document that takes long to read."""
    corpus = json.loads(pathlib.Path("tests/fixtures/synthetic/corpus.json").read_text(encoding="utf-8"))
    d = Document()
    for n in range(copies):
        for line in re.sub(r"\[\[\w+\|(.*?)\]\]", r"\1", corpus["ru"]).splitlines():
            # Copies differ: a page read once is remembered, and equal pages would take no time.
            d.add_paragraph(f"{line} ({n})" if n and line.strip() else line)
        if n:
            # The model is asked only about names not met before, so every page gets new ones.
            for k in range(8):
                parts = "бра вул гон дем жур зал кор лим".split()
                a, b = parts[n % 8] + parts[n // 8], parts[k]
                d.add_paragraph(f"Осмотр квартиры провёл {a.capitalize()}{b}ич, ключи принял {b.capitalize()}{a}юк.")
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    d.save(path)
    return path


def click_through(titles, wanted, shot, limit=600):
    """Presses the buttons of a system window or an installer the way a person would. Returns every text it saw."""
    from pywinauto import Desktop
    seen, end = [], time.time() + limit
    quiet = time.time()
    while time.time() < end:
        mine = [(h, o, t) for h, o, t in windows() if any(x in t for x in titles) and o not in [r.pid for r in running("shirma.exe")]]
        if not mine:
            if seen and time.time() - quiet > 5:
                return seen
            time.sleep(0.5)
            continue
        quiet = time.time()
        for h, _, _ in mine:
            now = texts_of(h)
            if now not in seen:
                seen.append(now)
                screen(f"{shot}-{len(seen)}")
            for backend in ("win32", "uia"):
                try:
                    pressed = False
                    for b in Desktop(backend=backend).window(handle=h).descendants():
                        name = b.window_text().replace("&", "").strip(" <>")
                        if name in wanted and b.is_visible() and b.is_enabled():
                            b.click() if hasattr(b, "click") else b.invoke()
                            pressed = True
                            break
                    if pressed:
                        break
                except Exception:
                    pass
        time.sleep(1)
    raise AssertionError(f"the window is still there: {seen[-1:]}")

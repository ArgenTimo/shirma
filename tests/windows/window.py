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


def begin(g, path):
    g.evaluate("p => { run(() => openDocument(p)) }", str(path))


def compare(g, shot=None):
    """The pages of a PDF or a scan next to the Word document: looks at each one and agrees. Returns how many."""
    pages = g.evaluate("comparing.c.pages")
    for n in range(1, pages + 1):
        shown = f"comparing.page === {n} && document.querySelector('.shot img')?.naturalWidth > 0"
        assert until(lambda: g.evaluate(shown), 60), f"page {n} is not shown"
        assert g.locator(".leaf p").count(), f"page {n} is empty"
        drawn = "[...document.querySelectorAll('.leaf .kept')].every(i => i.naturalWidth > 0)"
        assert until(lambda: g.evaluate(drawn), 30), f"pictures of page {n} are not shown"
        if shot:
            g.screenshot(path=shots / f"{shot}-compare-{n}.png")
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
    button(g, "goOn").first.click()
    # The start screen has cards too, so wait for this very button.
    assert until(lambda: button(g, "choiceHide").count(), 60), "the document did not return to the choice"
    return path


def read(g, path, shot=None, limit=1200, word=None):
    """`word`: words of the document; the Word file is taken on the way and must hold them."""
    begin(g, path)
    g.wait_for_selector(".sheet, .leaf, #notice:not([hidden])", timeout=limit * 1000)
    paper = pathlib.Path(path).suffix.lower() != ".docx"
    if g.locator(".leaf").count():
        assert paper, "a Word document must not be compared"
        say("compared pages:", compare(g, shot))
        # Not wait_for_function: it needs eval in the page, and the window forbids it.
        chosen = "!!document.querySelector('.card') && !document.querySelector('.leaf')"
        assert until(lambda: g.evaluate(chosen), 60), "the choice after comparing is not shown"
        if word:
            say("Word file:", as_word(g, word, shot).name)
        button(g, "choiceHide").click()
        g.wait_for_selector(".sheet, #notice:not([hidden])", timeout=limit * 1000)
    else:
        assert not paper or g.locator("#notice:not([hidden])").count(), "the pages were not shown for comparing"
    if shot:
        g.screenshot(path=shots / f"{shot}.png")
    assert g.locator(".sheet").count(), "message: " + g.locator("#notice p").first.inner_text()
    return (f"hidden {g.locator('mark:not(.Doubt):not(.open)').count()}, doubts {g.locator('mark.Doubt').count()}, "
            f"unchecked {g.locator('p.unchecked').count()}")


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


def back(g, translated):
    """The file itself stands in for a translation: this checks restoring, not the translator."""
    g.evaluate("p => { run(() => openTranslation(p)) }", str(translated))
    # The screen before this one has a row of buttons too, so wait for this very button.
    until(lambda: button(g, "finish").count() or g.locator("#notice:not([hidden])").count(), limit=600)
    assert button(g, "finish").count(), "message: " + g.locator("#notice p").first.inner_text()
    button(g, "finish").click()
    g.wait_for_selector(".path", timeout=60000)
    return g.locator(".path").inner_text().strip()


def there_and_back(g, path, shot):
    seen = read(g, path, shot)
    masked = save(g)
    left = [s for s in SECRETS if s in text(masked)]
    assert not left, "real data is left in the file"
    final = text(back(g, masked))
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

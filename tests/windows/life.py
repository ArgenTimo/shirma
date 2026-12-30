"""Ordinary life with the program: closing, crashes, locked files, moved folders, installing over."""
import person  # noqa: F401
import os, pathlib, shutil, subprocess, sys, time, winreg
import psutil, win32con, win32file, win32gui
from playwright.sync_api import sync_playwright
import window as w

setup = pathlib.Path(sys.argv[1])
model = pathlib.Path(sys.argv[2])
SHELL = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"


def install(log):
    r = subprocess.run([str(setup), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", f"/LOG={log}.log"]).returncode
    assert r == 0, f"installer exit code {r}"


def titles(g):
    return g.locator(".cases .name").all_inner_texts()


def personal(value):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, SHELL, 0, winreg.KEY_ALL_ACCESS) as k:
        old = winreg.QueryValueEx(k, "Personal")[0]
        winreg.SetValueEx(k, "Personal", 0, winreg.REG_EXPAND_SZ, value)
    return old


def refresh(g):
    g.evaluate("run(home)")
    g.wait_for_selector(".card")


def forget(g):
    """Removes the documents that were not read to the end."""
    g.evaluate("""async () => {
        for (const c of (await core("home")).cases) if (c.state === "reading") await core("delete", { id: c.id });
        await home();
    }""")


def message(g, limit=60):
    g.wait_for_selector("#notice:not([hidden])", timeout=limit * 1000)
    said = g.locator("#notice p").first.inner_text()
    w.button(g, "close").click()
    return said


with sync_playwright() as p:
    w.check("silent installation", lambda: install("one"))
    (w.data / "models").mkdir(parents=True, exist_ok=True)

    def no_model():
        subprocess.Popen([str(w.app)])
        box = w.until(lambda: [x for r in w.running("shirma.exe") for x in w.windows(r.pid) if win32gui.GetClassName(x[0]) == "#32770"], 40)
        assert box, "no window and no message"
        time.sleep(1)
        said = w.texts_of(box[0][0])
        w.screen("no-model")
        w.stop()
        assert "установлена не полностью" in said, said
        return said
    w.check("without the model file there is a message", no_model)
    shutil.copy(model, w.data / "models")

    word = w.contract(w.documents / "Мои договоры/Договор № 48 (копия).docx")
    long = w.contract(w.documents / "Длинный договор.docx", 40)

    def shortcut():
        global g
        links = list(w.desktop.glob("*.lnk"))
        assert [x.stem for x in links] == ["Ширма"], links
        os.startfile(links[0])
        g = w.connect(p)
    w.check("the shortcut on the desktop opens the program", shortcut)

    def second():
        h = w.main_window()
        win32gui.ShowWindow(h, win32con.SW_MINIMIZE)
        time.sleep(1)
        subprocess.Popen([str(w.app)])
        time.sleep(6)
        n = len(w.running("shirma.exe"))
        assert n == 1, f"{n} copies are running"
        assert not win32gui.IsIconic(w.main_window()), "the window stayed minimised"
        return "in front: " + str(win32gui.GetForegroundWindow() == w.main_window())
    w.check("a second start brings back the window", second)

    def locked(share, expect):
        h = win32file.CreateFile(str(word), win32con.GENERIC_READ | win32con.GENERIC_WRITE, share, None, win32con.OPEN_EXISTING, 0, None)
        try:
            w.begin(g, word)
            g.wait_for_selector(".review, #notice:not([hidden])", timeout=600000)
            opened = bool(g.locator(".review").count())
            said = "opened" if opened else message(g)
        finally:
            h.Close()
        assert opened == expect, said
        refresh(g)
        return said
    w.check("a document open in Word (Word lets others read)", lambda: locked(win32con.FILE_SHARE_READ, True))
    w.check("a document locked completely", lambda: locked(0, False))

    def busy_result():
        w.read(g, word)
        one = w.save(g)
        h = win32file.CreateFile(one, win32con.GENERIC_READ | win32con.GENERIC_WRITE, win32con.FILE_SHARE_READ, None, win32con.OPEN_EXISTING, 0, None)
        try:
            final = w.back(g, one)
        finally:
            h.Close()
        assert "Ковалевич" in w.text(final)
        h = win32file.CreateFile(final, win32con.GENERIC_READ | win32con.GENERIC_WRITE, win32con.FILE_SHARE_READ, None, win32con.OPEN_EXISTING, 0, None)
        try:
            again = w.back(g, one)
        finally:
            h.Close()
        refresh(g)
        assert again != final
        return f"{pathlib.Path(final).name}, then {pathlib.Path(again).name}"
    w.check("earlier results are open in Word", busy_result)

    def middle(end):
        """Ends the program while the model is reading."""
        global g
        w.begin(g, long)
        page = w.until(lambda: (lambda s: s if s.get("step") == "reading" and s.get("pages", 0) > 1 else None)(g.evaluate("core('status')")), 180)
        assert page, "reading did not begin: " + str(g.evaluate("core('status')"))
        time.sleep(3)
        assert w.running("llama-server.exe"), "the model is not running"
        before = time.time()
        end()
        gone = w.until(lambda: not w.running(), 20, 0.1)
        took = time.time() - before
        left = [x.info["name"] for x in w.running()]
        w.stop()
        g = w.launch(p)
        assert gone, f"still running: {left}"
        # The program offers to go on, and going on does not begin from the first page again.
        case = next(c for c in g.evaluate("core('home')")["cases"] if c["state"] == "reading")
        assert g.locator(".go").count() == 1 and case["page"] >= page["page"], case
        w.go_on(g)
        on = w.until(lambda: (lambda s: s if s.get("step") == "reading" and s.get("page", 0) >= case["page"] else None)(g.evaluate("core('status')")), 60)
        w.button(g, "cancel").click()
        g.wait_for_selector(".card", timeout=60000)
        forget(g)
        assert on, "it did not go on from the saved page"
        return f"page {page['page'] + 1} of {page['pages']}, all gone in {took:.1f} s; documents after the start: {len(titles(g))}"
    w.check("closing the window in the middle of reading", lambda: middle(w.close))

    def kill():
        for x in w.running("shirma.exe"):
            x.kill()
    w.check("killing the program in the middle of reading", lambda: middle(kill))

    def crash_model():
        w.begin(g, long)
        w.until(lambda: g.evaluate("core('status')").get("step") == "reading" and w.running("llama-server.exe"), 180)
        time.sleep(2)
        for x in w.running("llama-server.exe"):
            x.kill()
        time.sleep(1)
        came = w.until(lambda: w.running("llama-server.exe"), 60)
        state = g.evaluate("core('status')")
        w.button(g, "cancel").click()
        g.wait_for_selector(".card", timeout=60000)
        forget(g)
        assert came and state["state"] == "working", state
        return "the model was started again; Cancel works"
    w.check("the model crashes in the middle of reading", crash_model)

    def survive():
        global g
        w.read(g, word)
        marks = w.count(g, "hidden")
        g.locator("mark:not(.Doubt):not(.open)").first.click()
        w.button(g, "showIt").first.click()
        time.sleep(1)
        after = w.count(g, "hidden")
        kill()
        w.until(lambda: not w.running(), 20)
        time.sleep(1)
        g = w.launch(p)
        assert word.name in titles(g), titles(g)
        w.open_case(g)
        g.wait_for_selector(".review", timeout=60000)
        now = w.count(g, "hidden")
        assert now == after and after < marks, (marks, after, now)
        refresh(g)
        return "the document and the last mark are there"
    w.check("killing during review keeps the document", survive)

    def changed_in_word():
        """Word itself is not on the test computer: the file is held and saved the way Word does it."""
        global g
        w.read(g, word)
        w.button(g, "rework").first.click()
        g.locator("#notice").get_by_role("button", name=g.evaluate("T.rework"), exact=True).click()
        # Without Word a sentence says so, and the person may try all the same.
        g.wait_for_selector(".how, #notice:not([hidden])", timeout=30000)
        none = w.button(g, "reworkTry").count() == 1
        if none:
            w.button(g, "reworkTry").click()
        g.wait_for_selector(".how", timeout=30000)
        copies = list((w.data / "cases").glob("*/word/*.docx"))
        assert len(copies) == 1 and "настоящие данные" in copies[0].name, copies
        copy = copies[0]
        time.sleep(2)
        # Whatever Windows has opened for a file without a program is not part of this check.
        if g.locator("#notice:not([hidden])").count():
            w.button(g, "close").click()
        d = w.Document(str(copy))
        d.add_paragraph("Дописал в Word Савельев Тимофей Ильич")
        fresh = copy.with_name("fresh.tmp")
        d.save(str(fresh))
        os.replace(fresh, copy)
        h = win32file.CreateFile(str(copy), win32con.GENERIC_READ | win32con.GENERIC_WRITE, win32con.FILE_SHARE_READ, None, win32con.OPEN_EXISTING, 0, None)
        try:
            time.sleep(4)
            assert g.locator(".how").count(), "taken while the file was still open"
            # The step survives a restart.
            kill()
            w.until(lambda: not w.running(), 20)
            g = w.launch(p)
            w.go_on(g)
            g.wait_for_selector(".how", timeout=30000)
            time.sleep(3)
            assert g.locator(".how").count() and copy.exists(), "taken while the file was still open"
        finally:
            h.Close()
        g.wait_for_selector(".review", timeout=600000)
        assert "Савельев" in w.words(g), "the changes are not in the document"
        assert w.until(lambda: not copy.parent.exists(), 10), "a readable copy is left"
        out = w.text(w.save(g))
        assert "Дописал" in out and "Савельев" not in out, out[-200:]
        refresh(g)
        return "no program for Word files" if none else "some program opens Word files"
    w.check("a document changed in Word", changed_in_word)

    def moved(where, make):
        global g
        w.close(); w.stop()
        if make:
            pathlib.Path(os.path.expandvars(where)).mkdir(parents=True, exist_ok=True)
        old = personal(where)
        try:
            g = w.launch(p, 40)
            # The document changed in Word before has been saved and waits for its translation.
            w.read(g, word, asks=True)
            return w.save(g)
        finally:
            personal(old)
    w.check("Documents moved to OneDrive", lambda: moved(r"%USERPROFILE%\OneDrive\Документы", True))
    w.check("the OneDrive folder is not there yet", lambda: moved(r"%USERPROFILE%\OneDrive 2\Документы", False))
    w.check("Documents on a disk that is not connected", lambda: moved(r"Q:\Документы", False))

    def restart():
        global g
        w.stop()
        g = w.launch(p)
    w.check("Documents are back", restart)

    def over():
        global g
        before = titles(g)
        assert before
        assert not w.close(), "still running"
        install("two")
        g = w.launch(p)
        assert titles(g) == before, (before, titles(g))
        w.open_case(g)
        g.wait_for_selector(".review, .path", timeout=60000)
        refresh(g)
        return f"{len(before)} documents"
    w.check("installing over keeps the documents", over)

    def over_running():
        os.startfile(setup)
        time.sleep(4)
        w.say("  4 s after a double click:", [t for _, _, t in w.windows()])
        box = w.until(lambda: [x for x in w.windows() if "Установ" in x[2] or "Setup" in x[2]], 60)
        w.screen("setup-while-open")
        said = w.texts_of(box[0][0]) if box else None
        for x in w.running(setup.name.lower(), setup.stem.lower() + ".tmp"):
            x.kill()
        assert box, "nothing on the screen for a minute"
        return said
    w.check("the installer while the program is open", over_running)

    def remove():
        kept = len(list((w.data / "cases").glob("*")))
        w.close(); w.stop()
        r = subprocess.run([str(w.app.parent / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode
        w.until(lambda: not w.app.parent.exists(), 20)
        # A program that opened a document from here (Word, WordPad) may stand in the folder: then it stays, but empty.
        left = [str(x.relative_to(w.app.parent)) for x in w.app.parent.rglob("*")] if w.app.parent.exists() else []
        inside = []
        for x in psutil.process_iter(["name"]):
            try:
                if pathlib.Path(x.cwd()).is_relative_to(w.app.parent):
                    inside.append(x.info["name"])
            except (psutil.Error, OSError):
                pass
        assert not left, f"files are left: {left[:20]}, in the folder: {inside}"
        assert not w.app.parent.exists() or inside, "the empty program folder is left and nobody holds it"
        assert len(list((w.data / "cases").glob("*"))) == kept
        install("three")
        g = w.launch(p)
        assert len(titles(g)) == kept
        return f"exit code {r}; the folder held by {inside or 'nobody'}; removed and installed again: {kept} documents are there"
    w.check("removal and a new installation keep the documents", remove)
    w.stop()
w.finish()

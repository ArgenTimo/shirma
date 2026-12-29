"""First day: the full installer by hand, first start, Word and PDF there and back, removal. No network at any moment."""
import person  # noqa: F401
import ctypes, os, pathlib, shutil, socket, sys
import win32con, win32gui
from playwright.sync_api import sync_playwright
import window as w

setup = pathlib.Path(sys.argv[1])
BUTTONS = ["Далее", "Установить", "Завершить", "Да", "OK", "ОК", "Yes", "Next", "Install", "Finish"]


def alone():
    try:
        socket.create_connection(("github.com", 443), 5).close()
    except OSError as e:
        assert not ctypes.windll.shell32.IsUserAnAdmin(), "this user is an administrator"
        return f"{pathlib.Path.home()}, {type(e).__name__}"
    raise AssertionError("the network is open")


def install():
    mine = w.downloads / setup.name
    mine.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(setup, mine)
    os.startfile(mine)
    seen = w.click_through(["Установка", "Ширма", "Setup"], BUTTONS, "install")
    for x in seen:
        w.say("  installer:", x[:400])
    assert w.app.exists(), "the program is not installed"
    size = sum(f.stat().st_size for f in (w.data / "models").glob("*"))
    assert size > 2_700_000_000, "no model"


with sync_playwright() as p:
    w.check("a normal user without a network", alone)
    w.check("the installer by its buttons", install)
    g = None

    def first():
        global g
        g = w.connect(p)
        g.screenshot(path=w.shots / "first.png")
        return "version " + g.evaluate("send('version')")
    w.check("the last page of the installer opens the program", first)
    if not g:
        w.stop()
        w.check("the program opens", lambda: globals().update(g=w.launch(p)))
    w.check("a Word document there and back", lambda: w.there_and_back(g, w.contract(w.documents / "Мои договоры/Договор № 48 (копия).docx"), "word"))
    pdf = w.documents / "Мои договоры/Договор № 1.pdf"
    pdf.write_bytes(pathlib.Path("tests/fixtures/synthetic/contract.pdf").read_bytes())
    w.check("a PDF there and back", lambda: w.there_and_back(g, pdf, "pdf"))
    scan = w.documents / "Скан.pdf"
    scan.write_bytes(pathlib.Path("tests/fixtures/synthetic/scan.pdf").read_bytes())
    w.check("a scan there and back", lambda: w.there_and_back(g, scan, "scan"))

    def told():
        before = w.notices()
        handle = w.main_window()
        win32gui.ShowWindow(handle, win32con.SW_MINIMIZE)
        g.evaluate("p => { run(() => openDocument(p)) }", str(pdf))
        said = w.until(lambda: [x for x in w.notices() if x not in before], 300, 2)
        w.screen("notice")
        win32gui.ShowWindow(handle, win32con.SW_RESTORE)
        g.wait_for_selector(".sheet", timeout=60000)
        g.evaluate("run(home)")
        g.wait_for_selector(".card")
        assert said, "Windows has no notification from the program"
        assert not [x for x in said if pdf.stem in x], "a notification names the document"
        return said
    w.check("a notification when a document is read behind other windows", told)

    def offline():
        w.button(g, "update").click()
        g.wait_for_selector("#notice:not([hidden])", timeout=90000)
        said = g.locator("#notice p").first.inner_text()
        assert not w.button(g, "updateGo").count()
        w.button(g, "close").click()
        return said
    w.check("the update button without a network", offline)

    def closing():
        left = w.close()
        assert not left, left
    w.check("closing leaves nothing running", closing)
    w.stop()

    def remove():
        saved = sorted(x.name for x in (w.documents / "Ширма").glob("*"))
        os.startfile(w.app.parent / "unins000.exe")
        seen = w.click_through(["Ширма", "Деинсталляция", "Удаление"], BUTTONS, "remove", 120)
        for x in seen:
            w.say("  uninstaller:", x[:600])
        w.until(lambda: not w.app.parent.exists(), 15)
        rest = [str(x.relative_to(w.local)) for x in [w.app.parent, *w.data.glob("*")] if x.exists()]
        w.say("  left:", rest)
        assert not w.app.parent.exists(), "the program folder is left: " + str(list(w.app.parent.rglob("*"))[:9])
        assert not list(w.desktop.glob("*.lnk")), "the shortcut is left"
        assert sorted(x.name for x in (w.documents / "Ширма").glob("*")) == saved, "saved files are gone"
        assert not list((w.data / "models").glob("*")), "the model is left"
        assert any("документы" in x.lower() for x in seen), "the uninstaller does not say what happens to the documents"
    w.check("removal", remove)
w.finish()

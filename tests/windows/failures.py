"""An update that goes wrong: killed half-way, a locked file. The program must stay usable and open again."""
import person  # noqa: F401
import os, pathlib, subprocess, sys, time
import win32con, win32file
from playwright.sync_api import sync_playwright
import window as w

old, new = map(pathlib.Path, sys.argv[1:3])
llama = w.app.parent / "llama"
SILENT = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1"]  # as the Update button does
wanted = set(pathlib.Path("files/new.txt").read_text(encoding="utf-8-sig").split())


def setups():
    return w.running(old.name.lower(), old.stem.lower() + ".tmp", new.name.lower(), new.stem.lower() + ".tmp")


def begin():
    """The earlier version, installed and not running."""
    w.stop()
    for x in setups():
        x.kill()
    time.sleep(1)
    r = subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
    assert r == 0, f"installer exit code {r}"


def update(limit=90):
    """Runs the update to the end. Returns: exit code, messages, how many times the program was opened."""
    job = subprocess.Popen([str(new), *SILENT])
    opened, said, end, quiet = set(), [], time.time() + limit, None
    while time.time() < end:
        opened |= {x.pid for x in w.running("shirma.exe")}
        for h, owner, _ in w.windows():
            try:
                if w.win32gui.GetClassName(h) != "#32770" or owner not in [x.pid for x in setups()]:
                    continue
                said.append(w.texts_of(h))
                w.screen(f"message-{len(said)}")
                w.win32gui.PostMessage(h, win32con.WM_CLOSE, 0, 0)  # the same as OK
            except w.win32gui.error:
                continue  # the window has just closed by itself
            time.sleep(1)
        if job.poll() is not None:
            quiet = quiet or time.time()
            if time.time() - quiet > 10:
                break
        time.sleep(0.05)
    assert job.poll() is not None, f"the installer is still there: {said}"
    return job.returncode, said, len(opened)


def complete():
    have = {x.name for x in llama.iterdir()}
    assert have == wanted, f"missing {wanted - have}, extra {have - wanted}"


with sync_playwright() as p:
    (w.data / "models").mkdir(parents=True, exist_ok=True)
    (w.data / "models/Qwen3.5-4B-Q4_K_M.gguf").write_bytes(b"the window needs only the name")

    def good():
        begin()
        code, said, opened = update()
        complete()
        assert (code, said, opened) == (0, [], 1), (code, said, opened)
        w.connect(p)
        return "opened once, files of the earlier version are gone"
    w.check("a good update", good)

    def killed():
        begin()
        before = {x.name for x in llama.iterdir()}
        subprocess.Popen([str(new), *SILENT])
        # aaa.txt comes first, the large file after it: this is the middle.
        assert w.until(lambda: (llama / "aaa.txt").exists(), 60, 0.001), "the copying did not begin"
        for x in setups():
            x.kill()
        time.sleep(1)
        lost = before - {x.name for x in llama.iterdir()}
        w.say("  after the kill: lost", len(lost), sorted(lost)[:5], "large file:", (llama / "bbb.bin").exists())
        try:
            w.launch(p, 25)
        finally:
            w.stop()
        assert not lost, lost
    w.check("the installer is killed half-way, the program still starts", killed)

    def again():
        code, said, opened = update()
        complete()
        assert (code, opened) == (0, 1), (code, said, opened)
        w.connect(p)
    w.check("running the installer again repairs everything", again)

    def locked(name, other):
        begin()
        if other:
            ask = f"$f = [IO.File]::Open('{llama / name}', 'Open', 'Read', 'None'); 'held'; Start-Sleep 600"
            holder = subprocess.Popen(["powershell", "-NoProfile", "-Command", ask], stdout=subprocess.PIPE,
                                      creationflags=subprocess.CREATE_NEW_CONSOLE)  # the installer asks it to close
            holder.stdout.readline()
        else:
            h = win32file.CreateFile(str(llama / name), win32con.GENERIC_READ, 0, None, win32con.OPEN_EXISTING, 0, None)
        try:
            code, said, opened = update()
            w.say("  exit code", code, "opened", opened, "said", said)
            if code == 0:
                complete()
            w.connect(p, 25)
            assert opened == 1, f"opened {opened} times"
            assert code == 0 or said, "nothing was said"
        finally:
            holder.kill() if other else h.Close()
        w.stop()
        code, _, opened = update()
        complete()
        assert (code, opened) == (0, 1), (code, opened)
        return "after unlocking the update goes through"
    w.check("a file is locked (model letters)", lambda: locked("letters-small.onnx", False))
    w.check("a library is locked by another program", lambda: locked("ggml-base.dll", True))
    w.stop()
w.finish()

"""The whole journey in the real window on Windows. The document is invented; button captions come from the window."""
import os, pathlib, subprocess, time
from docx import Document
from playwright.sync_api import sync_playwright

home = pathlib.Path(os.environ["HOME2"])
app = home / "AppData/Local/Programs/Shirma/shirma.exe"
shots = pathlib.Path("shots"); shots.mkdir(exist_ok=True)
source = home / "Documents/Договор № 1 (копия).pdf"
source.write_bytes(pathlib.Path("tests/fixtures/synthetic/contract.pdf").read_bytes())
started = time.time()

def say(*a):
    print(f"[{time.time() - started:5.0f} s]", *a, flush=True)

def connect(p, limit=90):
    """Waits for the window: after an update it opens again."""
    end = time.time() + limit
    while time.time() < end:
        try:
            b = p.chromium.connect_over_cdp("http://127.0.0.1:9222", timeout=3000)
            page = b.contexts[0].pages[0]
            page.wait_for_selector(".card", timeout=5000)
            return page
        except Exception:
            time.sleep(1)
    diagnose()
    raise SystemExit("the window did not open")

def diagnose():
    """What is on the screen and what is running."""
    from PIL import ImageGrab
    ImageGrab.grab().save(shots / "screen.png")
    ask = "Get-CimInstance Win32_Process | ? { $_.Name -match 'shirma|webview2|llama' } | % { $_.Name + ' ' + $_.CommandLine }"
    ask += "; Get-NetTCPConnection -State Listen | ? LocalPort -eq 9222; Get-WinEvent -FilterHashtable @{LogName='Application'; Level=2} -MaxEvents 5 -EA 0 | % Message"
    print(subprocess.run(["pwsh", "-c", ask], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout[:6000], flush=True)

def button(g, key):
    """A button by its key in the localisation dictionary."""
    return g.get_by_role("button", name=g.evaluate(f"T.{key}"), exact=True)

def offline():
    """From here on the firewall lets nothing out of the program, the model or the window engine."""
    llama = app.parent / "llama/llama-server.exe"
    ask = "$e = Get-ChildItem 'C:/Program Files (x86)/Microsoft/EdgeWebView/Application/*/msedgewebview2.exe' | % FullName;"
    ask += f"@('{app}', '{llama}') + $e | % {{ New-NetFirewallRule -DisplayName offline -Direction Outbound -Action Block -Program $_ | Out-Null }};"
    ask += "Set-NetFirewallProfile -All -Enabled True; (Get-NetFirewallRule -DisplayName offline).Count"
    print("blocked programs:", subprocess.run(["pwsh", "-c", ask], capture_output=True, text=True, check=True).stdout.strip(), flush=True)

def text(path):
    d = Document(path)
    cells = [c.text for t in d.tables for r in t.rows for c in r.cells]
    return "\n".join([x.text for x in d.paragraphs] + cells)

def read(g, path, shot):
    g.evaluate("p => { run(() => openDocument(p)) }", str(path))
    g.wait_for_selector(".sheet, #notice:not([hidden])", timeout=1200000); g.screenshot(path=shots / shot)
    assert g.locator(".sheet").count(), g.locator("#notice").inner_text()
    say("read", path.suffix, "hidden", g.locator("mark:not(.Doubt)").count(), "doubts", g.locator("mark.Doubt").count(),
        "unchecked", g.locator("p.unchecked").count())

with sync_playwright() as p:
    subprocess.Popen([str(app)])
    g = connect(p)
    old = g.evaluate("send('version')")
    say("opened version", old); g.screenshot(path=shots / "1.png")

    button(g, "update").click()
    button(g, "updateGo").wait_for(timeout=60000); g.screenshot(path=shots / "2.png")
    button(g, "updateGo").click()
    time.sleep(15)
    for _ in range(40):
        g = connect(p)
        try:
            new = g.evaluate("send('version')")
        except Exception:
            new = old
        if new != old:
            break
        time.sleep(2)
    assert new != old, "the version has not changed"
    say("updated to", new); g.screenshot(path=shots / "3.png")

    offline()
    button(g, "update").click()
    g.wait_for_selector("#notice:not([hidden])", timeout=90000); g.screenshot(path=shots / "offline.png")
    assert not button(g, "updateGo").count(), "the firewall did not block the program"
    say("offline, the update button says:", g.locator("#notice p").inner_text())
    button(g, "close").click()

    read(g, source, "4.png")
    if button(g, "checked").count():
        button(g, "checked").click(); time.sleep(1)
    button(g, "save").click(); time.sleep(3)
    for _ in range(4):
        if not g.locator("#notice:not([hidden])").count():
            break
        say("asked:", g.locator("#notice p").first.inner_text()); g.screenshot(path=shots / "ask.png")
        g.locator("#notice").get_by_role("button", name=g.evaluate("T.hideAll"), exact=True).click(); time.sleep(3)
    g.wait_for_selector(".path", timeout=60000); g.screenshot(path=shots / "5.png")
    masked = g.locator(".path").inner_text().strip()
    hidden = text(masked)
    for secret in ["Ковалевич", "Мельников", "2847561", "Барыкина", "BY86AKBB"]:
        assert secret not in hidden, "real data is left in the file"
    say("saved a file without real data")

    # The file itself stands in for a translation: this checks restoring, not the translator.
    g.evaluate("p => { run(() => openTranslation(p)) }", masked)
    button(g, "finish").wait_for(timeout=600000); g.screenshot(path=shots / "6.png")
    button(g, "finish").click()
    g.wait_for_selector(".path", timeout=60000); g.screenshot(path=shots / "7.png")
    final = text(g.locator(".path").inner_text().strip())
    for value in ["Ковалевич", "Мельникова", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in final, "the data did not come back"
    say("the data is back")

    # The same contract as a scan: tilted and noisy.
    scan = home / "Documents/Скан.pdf"
    scan.write_bytes(pathlib.Path("tests/fixtures/synthetic/scan.pdf").read_bytes())
    read(g, scan, "8.png")
    seen = g.locator(".sheet").inner_text()
    for value in ["Ковалевич", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in seen, "the scan was misread: " + value
    say("the whole journey is done")

"""The whole journey in the real window on Windows. The document is invented; button captions come from the window."""
import pathlib, subprocess, time
from playwright.sync_api import sync_playwright
from window import app, back, button, connect, documents, launch, read, save, say, shots, text, words, SECRETS

source = documents / "Договор № 1 (копия).pdf"
source.write_bytes(pathlib.Path("tests/fixtures/synthetic/contract.pdf").read_bytes())

def offline():
    """From here on the firewall lets nothing out of the program, the model or the window engine."""
    llama = app.parent / "llama/llama-server.exe"
    ask = "$e = Get-ChildItem 'C:/Program Files (x86)/Microsoft/EdgeWebView/Application/*/msedgewebview2.exe' | % FullName;"
    ask += f"@('{app}', '{llama}') + $e | % {{ New-NetFirewallRule -DisplayName offline -Direction Outbound -Action Block -Program $_ | Out-Null }};"
    ask += "Set-NetFirewallProfile -All -Enabled True; (Get-NetFirewallRule -DisplayName offline).Count"
    print("blocked programs:", subprocess.run(["pwsh", "-c", ask], capture_output=True, text=True, check=True).stdout.strip(), flush=True)

with sync_playwright() as p:
    g = launch(p)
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
    g.locator(".news").wait_for(timeout=10000)
    assert g.locator(".news li").count() and g.locator("#notice").is_hidden(), "the news are not a quiet panel"
    button(g, "newsRead").click()
    g.locator(".news").wait_for(state="detached", timeout=10000)
    assert g.evaluate("core('news')")["since"] is None, "the news were not remembered as read"

    offline()
    button(g, "update").click()
    g.wait_for_selector("#notice:not([hidden])", timeout=90000); g.screenshot(path=shots / "offline.png")
    assert not button(g, "updateGo").count(), "the firewall did not block the program"
    say("offline, the update button says:", g.locator("#notice p").inner_text())
    button(g, "close").click()

    say("PDF:", read(g, source, "4", word=["Ковалевич", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]))
    masked = save(g); g.screenshot(path=shots / "5.png")
    hidden = text(masked)
    for secret in SECRETS:
        assert secret not in hidden, "real data is left in the file"
    say("saved a file without real data")
    # The way back belongs to the document: the start screen names its next step, and a file dropped there is recognised.
    g.evaluate("run(home)")
    g.locator(".go").wait_for(timeout=60000); g.screenshot(path=shots / "6.png")
    step = g.evaluate("T.nextStep.waiting")
    assert g.locator(".go button").first.inner_text() == step, "the card does not name the next step"
    assert g.locator(".cases li").first.get_by_role("button", name=step, exact=True).count(), "nor does the list"
    final = text(back(g, masked, dropped=True, shot="7")); g.screenshot(path=shots / "7.png")
    for value in ["Ковалевич", "Мельникова", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in final, "the data did not come back"
    say("the data is back")

    # The same contract as a scan: tilted and noisy.
    scan = documents / "Скан.pdf"
    scan.write_bytes(pathlib.Path("tests/fixtures/synthetic/scan.pdf").read_bytes())
    say("scan:", read(g, scan, "8"))
    seen = words(g)
    for value in ["Ковалевич", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in seen, "the scan was misread: " + value
    say("the whole journey is done")

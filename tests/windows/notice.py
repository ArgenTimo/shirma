"""A notification when a step ends while the window is minimised. Runs as the user who is logged in: others have none."""
import pathlib, subprocess
import win32con, win32gui
from playwright.sync_api import sync_playwright
import window as w

TYPES = """[Console]::OutputEncoding = [Text.Encoding]::UTF8
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime] | Out-Null
$m = [Windows.UI.Notifications.ToastNotificationManager]
"""
POWERSHELL = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"
OURS = "app.shirma.desktop"


def ask(script):
    r = subprocess.run(["powershell.exe", "-NoProfile", "-Command", TYPES + script], capture_output=True, encoding="utf-8", errors="replace")
    if r.stderr.strip():
        w.say("  powershell:", r.stderr.strip()[:400])
    return [x.strip() for x in r.stdout.splitlines() if x.strip()]


def notices(name):
    return ask(f"$m::History.GetHistory('{name}') | % {{ $_.Content.InnerText }}")


def windows_itself():
    """If this fails, the computer shows no notifications at all and the next check says nothing about the program."""
    ask(f"""$x = New-Object Windows.Data.Xml.Dom.XmlDocument
$x.LoadXml('<toast><visual><binding template="ToastGeneric"><text>control</text></binding></visual></toast>')
$n = $m::CreateToastNotifier('{POWERSHELL}'); "setting $($n.Setting)"; $n.Show([Windows.UI.Notifications.ToastNotification]::new($x))""")
    assert w.until(lambda: notices(POWERSHELL), 20, 2), "no notifications on this computer"


with sync_playwright() as p:
    w.check("Windows shows notifications", windows_itself)
    g = w.launch(p)
    pdf = w.documents / "Договор № 1.pdf"
    pdf.parent.mkdir(parents=True, exist_ok=True)
    pdf.write_bytes(pathlib.Path("tests/fixtures/synthetic/contract.pdf").read_bytes())

    def told():
        handle = w.main_window()
        win32gui.ShowWindow(handle, win32con.SW_MINIMIZE)
        g.evaluate("p => { run(() => openDocument(p)) }", str(pdf))
        assert w.until(lambda: g.evaluate("send('call', {command: 'status', args: {}}).then(s => s.state === 'ready')"), 600, 1), "not read"
        said = w.until(lambda: notices(OURS), 20, 2)
        w.screen("notice")
        assert said, "Windows has no notification from the program"
        assert not [x for x in said if pdf.stem in x], "a notification names the document"
        return said
    w.check("a document is read behind other windows", told)
w.stop()
w.finish()

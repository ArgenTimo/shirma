"""Полный путь в настоящем окне на Windows. Документ выдуманный."""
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
    print(f"[{time.time() - started:5.0f} с]", *a, flush=True)

def connect(p, limit=90):
    """Ждёт окно программы: после обновления оно открывается заново."""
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
    raise SystemExit("окно не открылось")

def diagnose():
    """Что видно на экране и что запущено."""
    from PIL import ImageGrab
    ImageGrab.grab().save(shots / "screen.png")
    ask = "Get-CimInstance Win32_Process | ? { $_.Name -match 'shirma|webview2|llama' } | % { $_.Name + ' ' + $_.CommandLine }"
    ask += "; Get-NetTCPConnection -State Listen | ? LocalPort -eq 9222; Get-WinEvent -FilterHashtable @{LogName='Application'; Level=2} -MaxEvents 5 -EA 0 | % Message"
    print(subprocess.run(["pwsh", "-c", ask], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout[:6000], flush=True)

def text(path):
    d = Document(path)
    cells = [c.text for t in d.tables for r in t.rows for c in r.cells]
    return "\n".join([x.text for x in d.paragraphs] + cells)

with sync_playwright() as p:
    subprocess.Popen([str(app)])
    g = connect(p)
    old = g.evaluate("send('version')")
    say("открылась версия", old); g.screenshot(path=shots / "1.png")

    g.click("text=Обновить программу")
    g.wait_for_selector("text=Есть новая версия", timeout=60000); g.screenshot(path=shots / "2.png")
    g.click("text=Обновить сейчас")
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
    assert new != old, "версия не сменилась"
    say("обновилась до", new); g.screenshot(path=shots / "3.png")

    g.evaluate("p => { run(() => openDocument(p)) }", str(source))
    g.wait_for_selector(".sheet, #notice:not([hidden])", timeout=1200000); g.screenshot(path=shots / "4.png")
    assert g.locator(".sheet").count(), g.locator("#notice").inner_text()
    say("прочитан PDF, закрашено", g.locator("mark:not(.Doubt)").count(), "сомнений", g.locator("mark.Doubt").count())
    for name in ["Прочитано, всё в порядке", "Оставить все как есть"]:
        while g.locator(f"text={name}").count():
            g.locator(f"text={name}").first.click(); time.sleep(0.5)
    g.click("text=Всё верно, сохранить")
    g.wait_for_selector(".path, #notice:not([hidden])", timeout=60000); g.screenshot(path=shots / "5.png")
    masked = g.locator(".path").inner_text().strip()
    hidden = text(masked)
    for secret in ["Ковалевич", "Мельников", "2847561", "Барыкина", "BY86AKBB"]:
        assert secret not in hidden, "данные остались в файле"
    say("сохранён файл без настоящих данных")

    # Перевод заменяет сам файл: проверяем возврат данных, а не переводчика.
    g.evaluate("p => { run(() => openTranslation(p)) }", masked)
    g.wait_for_selector("text=Вернуть данные и сохранить", timeout=600000); g.screenshot(path=shots / "6.png")
    g.click("text=Вернуть данные и сохранить")
    g.wait_for_selector(".path", timeout=60000); g.screenshot(path=shots / "7.png")
    final = text(g.locator(".path").inner_text().strip())
    for value in ["Ковалевич", "Мельникова", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in final, "данные не вернулись"
    say("данные вернулись, путь пройден")

    # Тот же договор, но сканом: наклонён и с шумом.
    scan = home / "Documents/Скан.pdf"
    scan.write_bytes(pathlib.Path("tests/fixtures/synthetic/scan.pdf").read_bytes())
    g.evaluate("p => { run(() => openDocument(p)) }", str(scan))
    g.wait_for_selector(".sheet, #notice:not([hidden])", timeout=600000); g.screenshot(path=shots / "8.png")
    assert g.locator(".sheet").count(), g.locator("#notice").inner_text()
    seen = g.locator(".sheet").inner_text()
    for value in ["Ковалевич", "2847561", "Барыкина", "BY86AKBB30120000751930000000"]:
        assert value in seen, "скан прочитан с ошибкой: " + value
    say("прочитан скан, закрашено", g.locator("mark:not(.Doubt)").count(), "сомнений", g.locator("mark.Doubt").count())

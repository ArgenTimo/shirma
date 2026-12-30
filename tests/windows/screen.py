"""The window on the screens of ordinary laptops: does it fit, are the main buttons above the taskbar?"""
import ctypes, ctypes.wintypes, struct, sys, time
import win32api, win32con, win32gui
from playwright.sync_api import sync_playwright
import window as w

SCALES = [100, 125, 150, 175, 200, 225, 250, 300, 350]
user32 = ctypes.windll.user32


def scale(percent):
    """Sets the display scale the way the Settings window does; it has no documented function."""
    n, m = ctypes.c_uint32(), ctypes.c_uint32()
    user32.GetDisplayConfigBufferSizes(2, ctypes.byref(n), ctypes.byref(m))
    paths, modes = (ctypes.c_ubyte * (72 * n.value))(), (ctypes.c_ubyte * (64 * m.value))()
    if user32.QueryDisplayConfig(2, ctypes.byref(n), paths, ctypes.byref(m), modes, None):
        return "the display cannot be asked"
    source = bytes(paths[:12])
    get = ctypes.create_string_buffer(struct.pack("<iI", -3, 32) + source + bytes(12), 32)
    if user32.DisplayConfigGetDeviceInfo(get):
        return "the scale cannot be read"
    low, now, high = struct.unpack("<iii", get.raw[20:32])
    step = SCALES.index(percent) + low
    if step > high:
        return f"the largest scale of this display is {SCALES[high - low]}"
    put = ctypes.create_string_buffer(struct.pack("<iI", -4, 24) + source + struct.pack("<i", step), 24)
    r = user32.DisplayConfigSetDeviceInfo(put)
    time.sleep(3)
    return r and f"error {r}"


def size(x, y):
    m = win32api.EnumDisplaySettings(None, win32con.ENUM_CURRENT_SETTINGS)
    m.PelsWidth, m.PelsHeight = x, y
    m.Fields = win32con.DM_PELSWIDTH | win32con.DM_PELSHEIGHT
    r = win32api.ChangeDisplaySettings(m, 0)
    time.sleep(2)
    return r


def look(p, x, y, percent):
    w.stop()
    refused = scale(100) or size(x, y) or scale(percent)
    if refused:
        return f"not checked: {refused}"
    # The runner has no taskbar: reserve its 48 points the way the taskbar itself does.
    bar = round(48 * percent / 100)
    area = ctypes.wintypes.RECT(0, 0, x, y - bar)
    assert user32.SystemParametersInfoW(0x2F, 0, ctypes.byref(area), 2), "the work area cannot be set"
    g = w.launch(p)
    time.sleep(2)
    h = w.main_window()
    monitor = win32api.GetMonitorInfo(win32api.MonitorFromWindow(h))
    work, whole, box = monitor["Work"], monitor["Monitor"], win32gui.GetWindowRect(h)
    dpi = user32.GetDpiForWindow(h)
    name = f"screen-{x}x{y}-{percent}"
    w.read(g, w.contract(w.documents / "Договор.docx"))
    time.sleep(1)
    w.screen(name)
    assert g.evaluate("document.documentElement.scrollWidth <= innerWidth"), "the review is wider than the window"
    origin = win32gui.ClientToScreen(h, (0, 0))
    ratio = g.evaluate("devicePixelRatio")
    floor = work[3]

    def bottom_of(key):
        b = w.button(g, key).bounding_box()
        return round(origin[1] + (b["y"] + b["height"]) * ratio)

    bottom = bottom_of("save")
    assert whole[3] - floor >= bar, f"no room is reserved for the taskbar: {work} of {whole}"
    facts = f"dpi {dpi}, pixel ratio {ratio}, work area {work}, window {box}, the save button ends at {bottom}, the taskbar begins at {floor}"
    assert dpi == 96 * percent // 100, facts
    assert bottom <= floor, "the main button is under the taskbar: " + facts
    assert box[1] >= whole[1] - round(8 * percent / 100) - 2, "the title is above the screen: " + facts
    # The table of a returned translation, with its page beside it.
    w.table(g, w.save(g))
    time.sleep(1)
    w.screen(name + "-table")
    assert bottom_of("backSave") <= floor, "the button of the table is under the taskbar: " + facts
    assert g.evaluate("document.documentElement.scrollWidth <= innerWidth"), "the table is wider than the window"
    page = g.locator(".paper-view .view").bounding_box()
    assert page["height"] > 150, f"the page beside the table has {page['height']:.0f} points"
    return facts


with sync_playwright() as p:
    for x, y, percent in [(1920, 1080, 100), (1920, 1080, 125), (1920, 1080, 150), (1920, 1200, 150), (1280, 720, 100), (1366, 768, 100)]:
        w.check(f"{x}x{y} at {percent} %", lambda: look(p, x, y, percent))
    w.stop()
w.finish()

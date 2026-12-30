"""Clean page pictures turned into scans and phone photos."""
import cv2
import numpy as np


def _noise(shape, rng, sigma):
    return rng.normal(0, sigma, shape).astype(np.float32)


def scan(rgb, back, rng, tilt, grey, quality, bleed=0.07, fade=1.0):
    """A flatbed scan. `back` is the other side of the sheet, shining through. Returns JPEG bytes and the matrix page -> scan."""
    h, w = rgb.shape[:2]
    page = rgb.astype(np.float32)
    if back is not None and bleed:
        ghost = cv2.GaussianBlur(cv2.resize(back, (w, h))[:, ::-1].astype(np.float32), (0, 0), 2.2)
        page *= 1 - bleed * (1 - ghost.mean(axis=2, keepdims=True) / 255)
    page = 255 - (255 - page) * fade
    m = cv2.getRotationMatrix2D((w / 2, h / 2), tilt, 1.0)
    m[:, 2] += rng.uniform(-0.004, 0.004, 2) * w
    page = cv2.warpAffine(page, m, (w, h), flags=cv2.INTER_CUBIC, borderValue=(250, 250, 250))
    page = cv2.GaussianBlur(page, (0, 0), rng.uniform(0.45, 0.75))
    # Uneven light of the lamp and the grain of the paper.
    light = cv2.resize(rng.uniform(0.965, 1.0, (4, 3)).astype(np.float32), (w, h), interpolation=cv2.INTER_CUBIC)[..., None]
    page = page * light * np.array([0.992, 0.988, 0.972], np.float32) + _noise((h, w, 1), rng, 4.0)
    for _ in range(int(rng.integers(15, 40))):
        x, y = int(rng.integers(0, w)), int(rng.integers(0, h))
        cv2.circle(page, (x, y), int(rng.integers(1, 3)), (90, 90, 90), -1)
    page = np.clip(page, 0, 255).astype(np.uint8)
    if grey:
        page = cv2.cvtColor(page, cv2.COLOR_RGB2GRAY)
    else:
        page = page[..., ::-1]
    return cv2.imencode(".jpg", page, [cv2.IMWRITE_JPEG_QUALITY, quality])[1].tobytes(), np.vstack([m, [0, 0, 1]])


def photo(rgb, rng, strength=1.0, quality=82):
    """A sheet on a table, taken by a phone: curved, in perspective, with a shadow. Returns JPEG bytes and the
    homography page -> photo without the curve."""
    h, w = rgb.shape[:2]
    # The curve: rows go up and down along the width, as with an open book.
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float32)
    bend = 0.008 * h * strength
    phase = rng.uniform(0, 1)
    curved = cv2.remap(rgb, xs, ys + bend * np.sin(np.pi * (xs / w + phase)), cv2.INTER_CUBIC, borderValue=(255, 255, 255)).astype(np.float32)
    curved *= (1 - 0.07 * strength * (1 + np.cos(2 * np.pi * (xs / w + phase))) / 2)[..., None]
    W, H = int(w * 1.16), int(h * 1.13)
    j = lambda s: rng.uniform(0.2, 1) * s * strength
    ox, oy = (W - w) / 2, (H - h) / 2
    src = np.float32([[0, 0], [w, 0], [w, h], [0, h]])
    dst = np.float32([[ox + j(0.055 * w), oy + j(0.03 * h)], [ox + w - j(0.04 * w), oy + j(0.02 * h)],
                      [ox + w + j(0.025 * w), oy + h - j(0.015 * h)], [ox - j(0.03 * w), oy + h - j(0.02 * h)]])
    m = cv2.getPerspectiveTransform(src, dst)
    # The table: dark wood.
    grain = cv2.resize(rng.uniform(0, 1, (H // 6, 5)).astype(np.float32), (W, H), interpolation=cv2.INTER_CUBIC)
    table = np.dstack([92 + 28 * grain, 68 + 22 * grain, 50 + 18 * grain]).astype(np.float32)
    sheet = cv2.warpPerspective(curved, m, (W, H), flags=cv2.INTER_CUBIC)
    mask = cv2.warpPerspective(np.ones((h, w), np.float32), m, (W, H))[..., None]
    out = table * (1 - mask) + sheet * mask
    # The shadow of the hand with the phone and light falling off to a corner.
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    edge = (xx / W - rng.uniform(0.55, 0.8)) + 0.35 * (yy / H - 0.4)
    shade = 1 - 0.30 * strength / (1 + np.exp(-edge * 28))
    corner = 1 - 0.18 * np.hypot(xx / W - 0.35, yy / H - 0.35)
    out = out * (shade * corner)[..., None] * np.array([1.0, 0.975, 0.92], np.float32)
    out = cv2.GaussianBlur(out, (0, 0), 0.8) + _noise((H, W, 1), rng, 5) + _noise((H, W, 3), rng, 2.5)
    out = np.clip(out, 0, 255).astype(np.uint8)
    return cv2.imencode(".jpg", out[..., ::-1], [cv2.IMWRITE_JPEG_QUALITY, quality])[1].tobytes(), m


def rough(rgb, rng, spread):
    """A hurried photo as people send it: frame of 3:4, turned by a few degrees, a sheet that does not lie flat (a spread
    is folded in the middle), low light, strong compression. Returns JPEG bytes and the homography without the curve."""
    h, w = rgb.shape[:2]
    ys, xs = np.mgrid[0:h, 0:w].astype(np.float32)
    u = xs / w
    fold = np.abs(u - 0.5) if spread else np.sin(np.pi * u * rng.uniform(0.7, 1.2))
    lift = 0.022 * h * fold * (0.4 + 0.6 * ys / h)
    page = cv2.remap(rgb, xs, ys + lift, cv2.INTER_CUBIC, borderValue=(255, 255, 255)).astype(np.float32)
    if spread:
        page *= (1 - 0.35 * np.exp(-((u - 0.5) / 0.018) ** 2))[..., None]
    tall = h >= w
    W = int(max(w * 1.12, h * 1.08 * 0.75)) if tall else int(max(w * 1.1, h * 1.12 * 4 / 3))
    H = int(W / 0.75) if tall else int(W * 0.75)
    t = np.deg2rad(rng.uniform(1.5, 3.2) * rng.choice([-1, 1]))
    c, s = np.cos(t), np.sin(t)
    corners = np.float32([[-w / 2, -h / 2], [w / 2, -h / 2], [w / 2, h / 2], [-w / 2, h / 2]])
    turned = corners @ np.float32([[c, s], [-s, c]])
    squeeze = np.float32([[rng.uniform(0.93, 0.98), 0.97], [rng.uniform(0.93, 0.98), 0.98], [1.0, 1.0], [1.0, 0.99]])
    dst = (turned * squeeze * 0.97 + np.float32([W / 2, H / 2])).astype(np.float32)
    m = cv2.getPerspectiveTransform(np.float32([[0, 0], [w, 0], [w, h], [0, h]]), dst)
    ground = np.full((H, W, 3), (118, 112, 104), np.float32) + _noise((H, W, 1), rng, 6)
    sheet = cv2.warpPerspective(page, m, (W, H), flags=cv2.INTER_CUBIC)
    mask = cv2.warpPerspective(np.ones((h, w), np.float32), m, (W, H))[..., None]
    out = ground * (1 - mask) + sheet * mask
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    side = rng.choice([-1, 1])
    out *= (0.80 + 0.16 * side * (xx / W - 0.5) - 0.12 * (yy / H - 0.5))[..., None] * np.array([1.0, 0.96, 0.87], np.float32)
    k = 0.72
    out = cv2.resize(out, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
    out = cv2.GaussianBlur(out, (0, 0), 0.65) + _noise(out.shape[:2] + (1,), rng, 5.5)
    out = np.clip(out, 0, 255).astype(np.uint8)
    return cv2.imencode(".jpg", out[..., ::-1], [cv2.IMWRITE_JPEG_QUALITY, 58])[1].tobytes(), np.diag([k, k, 1.0]) @ m

"""Stamps, signatures, logos and pictures: drawn, never taken from real papers."""
import io
import math
import random

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

FONTS = "/usr/share/fonts/truetype/liberation/"


def png(image):
    out = io.BytesIO()
    image.save(out, "PNG", optimize=True)
    return out.getvalue()


def around(image, text, radius, size, start, colour, font):
    """Letters along a circle, clockwise from the angle `start`."""
    face = ImageFont.truetype(FONTS + font, size)
    c, angle = image.width / 2, start
    for ch in text:
        w = face.getlength(ch)
        angle += math.degrees(w / 2 / radius)
        tile = Image.new("RGBA", (size * 2, size * 2))
        ImageDraw.Draw(tile).text((size, size), ch, font=face, fill=colour, anchor="mm")
        tile = tile.rotate(-angle, resample=Image.BICUBIC)
        x, y = c + radius * math.sin(math.radians(angle)), c - radius * math.cos(math.radians(angle))
        image.alpha_composite(tile, (int(x - size), int(y - size)))
        angle += math.degrees(w / 2 / radius)


def stamp(outer, inner, seed=1, colour=(36, 62, 158)):
    n, rnd = 700, random.Random(seed)
    im = Image.new("RGBA", (n, n))
    d, ink = ImageDraw.Draw(im), (*colour, 255)
    d.ellipse((8, 8, n - 8, n - 8), outline=ink, width=9)
    d.ellipse((24, 24, n - 24, n - 24), outline=ink, width=3)
    d.ellipse((150, 150, n - 150, n - 150), outline=ink, width=4)
    face = ImageFont.truetype(FONTS + "LiberationSans-Bold.ttf", 60)
    length = sum(face.getlength(c) for c in outer)
    size = int(min(62, 60 * (2 * math.pi * 265 * 0.96) / length))
    around(im, outer, 265, size, -170, ink, "LiberationSans-Bold.ttf")
    lines = inner.split("\n")
    face = ImageFont.truetype(FONTS + "LiberationSans-Bold.ttf", 46)
    for i, line in enumerate(lines):
        d.text((n / 2, n / 2 + (i - (len(lines) - 1) / 2) * 56), line, font=face, fill=ink, anchor="mm")
    # Ink lies unevenly.
    a = np.asarray(im).copy()
    noise = np.random.default_rng(seed).random((18, 18)).astype(np.float32)
    noise = cv2.resize(noise, (n, n), interpolation=cv2.INTER_CUBIC)
    a[..., 3] = (a[..., 3] * np.clip(0.45 + 0.6 * noise, 0.3, 0.95)).astype(np.uint8)
    return png(Image.fromarray(a).rotate(rnd.uniform(-25, 25), resample=Image.BICUBIC))


def square(lines, seed=1, colour=(36, 62, 158)):
    """A rectangular office stamp with an entry number."""
    im = Image.new("RGBA", (900, 90 + 80 * len(lines)))
    d, ink = ImageDraw.Draw(im), (*colour, 215)
    d.rectangle((6, 6, im.width - 7, im.height - 7), outline=ink, width=8)
    face = ImageFont.truetype(FONTS + "LiberationSans-Bold.ttf", 52)
    for i, line in enumerate(lines):
        d.text((im.width / 2, 80 + 80 * i), line, font=face, fill=ink, anchor="mm")
    return png(im)


def signature(seed, colour=(24, 40, 120)):
    rnd = random.Random(seed)
    n = rnd.randint(9, 14)
    xs = np.linspace(60, 820, n) + [rnd.uniform(-55, 55) for _ in range(n)]
    ys = [170 + rnd.uniform(-130, 130) * (1 - 0.6 * i / n) for i in range(n)]
    pts = np.array(list(zip(xs, ys)))
    pts = np.vstack([pts, [[880, 120 + rnd.uniform(-40, 40)], [200, 260], [930, 235]]])
    curve = []
    for i in range(1, len(pts) - 2):
        p0, p1, p2, p3 = pts[i - 1:i + 3]
        for t in np.linspace(0, 1, 30):
            curve.append(0.5 * ((2 * p1) + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t ** 2
                                + (-p0 + 3 * p1 - 3 * p2 + p3) * t ** 3))
    mask = np.zeros((340, 1000), np.uint8)
    for i in range(len(curve) - 1):
        a, b = curve[i], curve[i + 1]
        wide = 4 + int(4 * abs(math.sin(i / 23)))
        cv2.line(mask, tuple(int(v) for v in a), tuple(int(v) for v in b), 255, wide, cv2.LINE_AA)
    out = np.zeros((340, 1000, 4), np.uint8)
    out[..., :3], out[..., 3] = colour, mask
    return png(Image.fromarray(out))


def logo(seed=1):
    im = Image.new("RGBA", (500, 500))
    d = ImageDraw.Draw(im)
    d.regular_polygon((250, 250, 235), 6, fill=(20, 110, 90, 255))
    d.ellipse((130, 130, 370, 370), fill=(255, 255, 255, 255))
    d.polygon([(250, 150), (340, 330), (160, 330)], fill=(225, 140, 30, 255))
    d.rectangle((235, 60 + seed * 5, 265, 150), fill=(255, 255, 255, 255))
    return png(im)


def portrait(seed=3):
    """A place for a photograph: a face made of ellipses."""
    y, x = np.mgrid[0:800, 0:600].astype(np.float32)
    a = np.dstack([170 + y / 16, 180 + x / 20, 196 + y / 30])
    im = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    d = ImageDraw.Draw(im)
    d.ellipse((90, 560, 510, 1000), fill=(52, 60, 84))
    d.ellipse((175, 170, 425, 540), fill=(222, 184, 158))
    d.pieslice((160, 130, 440, 460), 180, 360, fill=(74, 52, 40))
    for ex in (245, 355):
        d.ellipse((ex - 20, 330, ex + 20, 352), fill=(250, 250, 250))
        d.ellipse((ex - 9, 331, ex + 9, 351), fill=(50, 60, 70))
    d.arc((255, 400, 345, 470), 20, 160, fill=(150, 70, 70), width=7)
    a = cv2.GaussianBlur(np.asarray(im), (0, 0), 3)
    a = a + np.random.default_rng(seed).normal(0, 5, a.shape)
    return png(Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)))

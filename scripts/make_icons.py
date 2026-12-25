"""生成应用图标（纯标准库，无 PIL 依赖）：
- icons/32x32.png / 128x128.png / 128x128@2x.png / icon.png
- icons/icon.ico（包含 16/32/48 的 BMP 条目 + 256 的 PNG 条目）
用法：python scripts/make_icons.py
"""
import math
import struct
import zlib
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "src-tauri" / "icons"
BASE = 256
SS = 3  # 超采样倍数
BIG = BASE * SS


def lerp(a, b, t):
    return a + (b - a) * t


def mix(c1, c2, t):
    return tuple(int(round(lerp(c1[i], c2[i], t))) for i in range(len(c1)))


def in_rounded_rect(x, y, x0, y0, x1, y1, r):
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def in_triangle(px, py, a, b, c):
    def sign(p1, p2, p3):
        return (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1])

    d1 = sign((px, py), a, b)
    d2 = sign((px, py), b, c)
    d3 = sign((px, py), c, a)
    has_neg = d1 < 0 or d2 < 0 or d3 < 0
    has_pos = d1 > 0 or d2 > 0 or d3 > 0
    return not (has_neg and has_pos)


def sample(x, y):
    """返回 (r,g,b,a) 0..255，坐标范围 0..1。"""
    # 圆角方形底
    if not in_rounded_rect(x, y, 0.02, 0.02, 0.98, 0.98, 0.22):
        return (0, 0, 0, 0)
    # 渐变背景：#34d399 -> #059669（左上到右下）
    t = min(1.0, max(0.0, (x + y) / 2.0))
    bg = mix((52, 211, 153), (5, 150, 105), t)

    # 白色聊天气泡
    bubble = in_rounded_rect(x, y, 0.18, 0.21, 0.82, 0.64, 0.11)
    tail = in_triangle(x, y, (0.27, 0.60), (0.27, 0.80), (0.43, 0.64))
    if bubble or tail:
        # 气泡里的三个圆点
        for cx in (0.335, 0.5, 0.665):
            if (x - cx) ** 2 + (y - 0.425) ** 2 <= 0.045 ** 2:
                return (5, 150, 105, 255)
        return (255, 255, 255, 255)
    return (*bg, 255)


def render_base():
    """渲染 BIG x BIG 的浮点数组，返回每像素 premultiplied RGBA 列表。"""
    rows = []
    for by in range(BIG):
        y = (by + 0.5) / BIG
        row = []
        for bx in range(BIG):
            x = (bx + 0.5) / BIG
            r, g, b, a = sample(x, y)
            row.append((r * a, g * a, b * a, a))
        rows.append(row)
    return rows


def downsample(rows, size):
    """把 BIG 网格缩减到 size x size，返回 RGBA bytes（非预乘）。"""
    out = bytearray()
    step = BIG / size
    for oy in range(size):
        y0, y1 = int(oy * step), int((oy + 1) * step)
        for ox in range(size):
            x0, x1 = int(ox * step), int((ox + 1) * step)
            r = g = b = a = 0.0
            n = 0
            for yy in range(y0, y1):
                row = rows[yy]
                for xx in range(x0, x1):
                    pr, pg, pb, pa = row[xx]
                    r += pr
                    g += pg
                    b += pb
                    a += pa
                    n += 1
            if a <= 0.5:
                out += bytes((0, 0, 0, 0))
            else:
                out += bytes(
                    (
                        max(0, min(255, int(round(r / a)))),
                        max(0, min(255, int(round(g / a)))),
                        max(0, min(255, int(round(b / a)))),
                        max(0, min(255, int(round(a / n)))),
                    )
                )
    return bytes(out)


def png_bytes(w, h, rgba):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    raw = bytearray()
    for y in range(h):
        raw.append(0)
        raw += rgba[y * w * 4 : (y + 1) * w * 4]
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def dib_bytes(w, h, rgba):
    """32 位 BMP 条目（ICO 内部格式：高度写 2 倍 + AND 掩码）。"""
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, w * h * 4, 0, 0, 0, 0)
    pixels = bytearray()
    for y in range(h - 1, -1, -1):
        for x in range(w):
            r, g, b, a = rgba[(y * w + x) * 4 : (y * w + x) * 4 + 4]
            pixels += bytes((b, g, r, a))
    mask_row = ((w + 31) // 32) * 4
    mask = bytes(mask_row * h)
    return header + bytes(pixels) + mask


def ico_bytes(images):
    """images: [(size, payload_bytes, is_png)]"""
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries = b""
    data = b""
    for size, payload, _is_png in images:
        s = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", s, s, 0, 0, 1, 32, len(payload), offset)
        data += payload
        offset += len(payload)
    return header + entries + data


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    rows = render_base()
    grids = {}
    for size in (256, 128, 48, 32, 16):
        grids[size] = downsample(rows, size)

    (OUT / "32x32.png").write_bytes(png_bytes(32, 32, grids[32]))
    (OUT / "128x128.png").write_bytes(png_bytes(128, 128, grids[128]))
    (OUT / "128x128@2x.png").write_bytes(png_bytes(256, 256, grids[256]))
    (OUT / "icon.png").write_bytes(png_bytes(256, 256, grids[256]))

    images = []
    for size in (16, 32, 48):
        images.append((size, dib_bytes(size, size, grids[size]), False))
    images.append((256, png_bytes(256, 256, grids[256]), True))
    (OUT / "icon.ico").write_bytes(ico_bytes(images))

    for f in ("32x32.png", "128x128.png", "128x128@2x.png", "icon.png", "icon.ico"):
        print(f, (OUT / f).stat().st_size, "bytes")


if __name__ == "__main__":
    main()
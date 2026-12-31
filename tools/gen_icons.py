#!/usr/bin/env python3
"""
Generate razor-sharp, 8x-supersampled multi-resolution Windows .ico files
for Option L (Bilingual Rings — EN ∩ EL) in the Radix Dark Gray palette.

Sizes: 16, 20, 24, 32, 48, 64, 128, 256 px (covers 100%, 125%, 150%, 200%, 300% Windows DPI).
Outputs:
  - pill/assets/app.ico             (Idle / App & Taskbar icon)
  - pill/assets/tray_recording.ico  (Recording tray state with Radix Red center dot)
"""
import math, os, struct, zlib

SIZES = [16, 20, 24, 32, 48, 64, 128, 256]

def encode_png(w: int, h: int, rgba: bytes) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    raw = bytearray()
    stride = w * 4
    for y in range(h):
        raw.append(0)
        raw.extend(rgba[y * stride:(y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")

def write_ico(path: str, images: list[tuple[int, bytes]]):
    # Standard PNG-compressed ICO format (native since Windows Vista, crisp 32-bit RGBA)
    header = struct.pack("<HHH", 0, 1, len(images))
    entries = bytearray()
    payload = bytearray()
    offset = 6 + 16 * len(images)
    for sz, png in images:
        dim = 0 if sz >= 256 else sz
        entries.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset))
        payload.extend(png)
        offset += len(png)
    with open(path, "wb") as f:
        f.write(header + entries + payload)

def render_option_l(size: int, recording: bool) -> bytes:
    """Render Option L (overlapping EN ∩ EL rings) at exact pixel size with 6x6 supersampling."""
    ss = 6 if size <= 64 else 4
    # Tune stroke thickness slightly bolder at small tray sizes (16/20/24px) for crispness
    if size <= 16:
        stroke_frac = 0.138
        right_rgb = (0x9A, 0x9A, 0x9A)
    elif size <= 24:
        stroke_frac = 0.122
        right_rgb = (0x8E, 0x8E, 0x8E)
    elif size <= 32:
        stroke_frac = 0.110
        right_rgb = (0x85, 0x85, 0x85)
    else:
        stroke_frac = 0.098
        right_rgb = (0x7B, 0x7B, 0x7B)

    left_rgb = (0xEE, 0xEE, 0xEE)  # Radix Gray 12
    red_rgb = (0xE5, 0x48, 0x4D)   # Radix Red 9

    # Normalized coordinates in [0, 1]
    r = 0.275
    half_sw = stroke_frac * 0.5
    lx, ly = 0.370, 0.500
    rx, ry = 0.630, 0.500
    dot_r = 0.088 if size <= 24 else 0.075

    out = bytearray(size * size * 4)
    inv_ss = 1.0 / ss
    inv_sz = 1.0 / size
    norm = 1.0 / (ss * ss)

    for py in range(size):
        for px in range(size):
            ar = ag = ab = aa = 0.0
            for sy in range(ss):
                y = (py + (sy + 0.5) * inv_ss) * inv_sz
                dy = y - ly
                dy2 = dy * dy
                for sx in range(ss):
                    x = (px + (sx + 0.5) * inv_ss) * inv_sz
                    dl = math.sqrt((x - lx) ** 2 + dy2)
                    dr = math.sqrt((x - rx) ** 2 + dy2)
                    in_l = abs(dl - r) <= half_sw
                    in_r = abs(dr - r) <= half_sw
                    in_dot = recording and ((x - 0.5) ** 2 + dy2 <= dot_r * dot_r)

                    if in_dot:
                        ar += red_rgb[0]; ag += red_rgb[1]; ab += red_rgb[2]; aa += 1.0
                    elif in_l:
                        # Left crisp bright ring passes cleanly on top
                        ar += left_rgb[0]; ag += left_rgb[1]; ab += left_rgb[2]; aa += 1.0
                    elif in_r:
                        ar += right_rgb[0]; ag += right_rgb[1]; ab += right_rgb[2]; aa += 1.0

            a = aa * norm
            idx = (py * size + px) * 4
            if a > 1e-4:
                out[idx]     = min(255, int(round(ar / aa)))
                out[idx + 1] = min(255, int(round(ag / aa)))
                out[idx + 2] = min(255, int(round(ab / aa)))
                out[idx + 3] = min(255, int(round(a * 255.0)))
    return bytes(out)

def render_wide_tile(w: int, h: int) -> bytes:
    """Render Option L centered inside a wide transparent tile (e.g. 310x150)."""
    sq = min(w, h)
    icon = render_option_l(sq, False)
    out = bytearray(w * h * 4)
    ox = (w - sq) // 2
    oy = (h - sq) // 2
    for y in range(sq):
        src_row = icon[y * sq * 4:(y + 1) * sq * 4]
        dst_off = ((y + oy) * w + ox) * 4
        out[dst_off:dst_off + sq * 4] = src_row
    return bytes(out)

def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    assets = os.path.join(root, "pill", "assets")
    msix_assets = os.path.join(root, "msix", "Assets")
    os.makedirs(assets, exist_ok=True)
    os.makedirs(msix_assets, exist_ok=True)

    idle_imgs = []
    rec_imgs = []
    for sz in SIZES:
        idle_png = encode_png(sz, sz, render_option_l(sz, False))
        rec_png = encode_png(sz, sz, render_option_l(sz, True))
        idle_imgs.append((sz, idle_png))
        rec_imgs.append((sz, rec_png))

    write_ico(os.path.join(assets, "app.ico"), idle_imgs)
    write_ico(os.path.join(assets, "tray_recording.ico"), rec_imgs)

    # Generate required Microsoft Store MSIX visual assets (including unplated taskbar sizes)
    msix_squares = {
        "StoreLogo.png": 50,
        "Square44x44Logo.png": 44,
        "Square44x44Logo.targetsize-24_altform-unplated.png": 24,
        "Square44x44Logo.targetsize-48_altform-unplated.png": 48,
        "Square150x150Logo.png": 150,
    }
    for name, sz in msix_squares.items():
        with open(os.path.join(msix_assets, name), "wb") as f:
            f.write(encode_png(sz, sz, render_option_l(sz, False)))
    with open(os.path.join(msix_assets, "Wide310x150Logo.png"), "wb") as f:
        f.write(encode_png(310, 150, render_wide_tile(310, 150)))

    print(f"Wrote {assets}/app.ico ({os.path.getsize(os.path.join(assets, 'app.ico')):,} bytes)")
    print(f"Wrote {assets}/tray_recording.ico ({os.path.getsize(os.path.join(assets, 'tray_recording.ico')):,} bytes)")
    print(f"Wrote {len(msix_squares) + 1} MSIX Store PNG assets in {msix_assets}/")

if __name__ == "__main__":
    main()

"""Build Windows icons and installer panels from rdp-rust.svg / rdp-rust-dev.svg."""

import argparse
import io
import pathlib
import struct

try:
    import resvg_py
except ImportError:
    resvg_py = None

# The taskbar uses 24 pixels, and 30, 36 and 48 on scaled displays.
SIZES = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 96, 128, 256]

PALETTES = {
    "release": {
        "svg": "rdp-rust.svg",
        "ico": "rdp-rust.ico",
        "png": "rdp-rust.png",
        "wizard": "installer/wizard.png",
        "outer": ((0xFF, 0xAC, 0x49), (0xFF, 0x62, 0x1B)),
        "inner": ((0x37, 0x3C, 0x4B), (0x15, 0x17, 0x1D)),
        "panel_bg": (0x1A, 0x1A, 0x1E, 0xFF),
    },
    "dev": {
        "svg": "rdp-rust-dev.svg",
        "ico": "rdp-rust-dev.ico",
        "png": "rdp-rust-dev.png",
        "wizard": "installer/wizard-dev.png",
        "outer": ((0x38, 0xBD, 0xF8), (0x02, 0x84, 0xC7)),
        "inner": ((0x1E, 0x29, 0x3B), (0x0F, 0x17, 0x2A)),
        "panel_bg": (0x0F, 0x17, 0x2A, 0xFF),
    },
}


def _lerp(c0, c1, t):
    t = max(0.0, min(1.0, t))
    return tuple(int(round(a + (b - a) * t)) for a, b in zip(c0, c1))


def _render_with_pillow(spec, size):
    from PIL import Image, ImageDraw

    ss = 4
    w = size * ss
    unit = w / 24.0
    img = Image.new("RGBA", (w, w), (0, 0, 0, 0))

    def draw_gradient_rrect(inset, radius, slope, c0, c1):
        x0 = inset * unit
        side = w - 2.0 * x0
        x1 = x0 + side
        mask = Image.new("L", (w, w), 0)
        ImageDraw.Draw(mask).rounded_rectangle(
            [x0, x0, x1 - 1, x1 - 1], radius=radius * unit, fill=255
        )
        grad = Image.new("RGBA", (w, w), (0, 0, 0, 0))
        px = grad.load()
        dx, dy = slope * side, side
        denom = dx * dx + dy * dy
        ix0, ix1 = max(0, int(x0) - 1), min(w, int(x1) + 2)
        for y in range(ix0, ix1):
            vy = y - x0
            for x in range(ix0, ix1):
                vx = x - x0
                t = (vx * dx + vy * dy) / denom
                r, g, b = _lerp(c0, c1, t)
                px[x, y] = (r, g, b, 255)
        img.paste(grad, (0, 0), mask)

    draw_gradient_rrect(1.0, 5.0, 0.35, *spec["outer"])
    draw_gradient_rrect(3.5, 3.0, 0.25, *spec["inner"])
    pointer = [(x * unit, y * unit) for x, y in [(7, 7), (19, 12), (14, 14), (12, 19)]]
    ImageDraw.Draw(img).polygon(pointer, fill=(255, 255, 255, 255))
    out = img.resize((size, size), Image.Resampling.LANCZOS)
    buf = io.BytesIO()
    out.save(buf, format="PNG")
    return buf.getvalue()


def _render_panel_with_pillow(spec):
    from PIL import Image

    panel = Image.new("RGBA", (328, 628), spec["panel_bg"])
    logo = Image.open(io.BytesIO(_render_with_pillow(spec, 192)))
    panel.alpha_composite(logo, (68, 218))
    buf = io.BytesIO()
    panel.save(buf, format="PNG")
    return buf.getvalue()


def build_variant(folder, variant):
    spec = PALETTES[variant]
    svg = (folder / spec["svg"]).read_text(encoding="utf-8").strip()
    if resvg_py is not None:
        pictures = [
            bytes(resvg_py.svg_to_bytes(svg_string=svg, width=size, height=size))
            for size in SIZES
        ]
        bg_hex = "#{:02x}{:02x}{:02x}".format(*spec["panel_bg"][:3])
        logo = svg.replace("<svg ", '<svg x="68" y="218" width="192" height="192" ', 1)
        panel_svg = (
            '<svg xmlns="http://www.w3.org/2000/svg" width="328" height="628">'
            f'<rect width="328" height="628" fill="{bg_hex}"/>'
            f"{logo}</svg>"
        )
        panel_bytes = bytes(resvg_py.svg_to_bytes(svg_string=panel_svg))
    else:
        pictures = [_render_with_pillow(spec, size) for size in SIZES]
        panel_bytes = _render_panel_with_pillow(spec)

    header, offset = struct.pack("<HHH", 0, 1, len(SIZES)), 6 + 16 * len(SIZES)
    for size, picture in zip(SIZES, pictures):
        header += struct.pack(
            "<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(picture), offset
        )
        offset += len(picture)
    (folder / spec["ico"]).write_bytes(header + b"".join(pictures))
    (folder / spec["png"]).write_bytes(pictures[-1])
    (folder.parent / spec["wizard"]).write_bytes(panel_bytes)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--variant", choices=["all", "release", "dev"], default="all")
    args = parser.parse_args()
    folder = pathlib.Path(__file__).parent
    variants = ["release", "dev"] if args.variant == "all" else [args.variant]
    for variant in variants:
        build_variant(folder, variant)


if __name__ == "__main__":
    main()

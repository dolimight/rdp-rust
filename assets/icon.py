"""Build Windows icons and the installer panel from rdp-rust.svg with resvg_py 0.5.0."""

import pathlib
import struct

import resvg_py

# The taskbar uses 24 pixels, and 30, 36 and 48 on scaled displays.
SIZES = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 96, 128, 256]


def main():
    folder = pathlib.Path(__file__).parent
    svg = (folder / "rdp-rust.svg").read_text(encoding="utf-8").strip()
    # Rasterize the vector at each native size, including fractional Windows scaling.
    pictures = [bytes(resvg_py.svg_to_bytes(svg_string=svg, width=size, height=size)) for size in SIZES]
    header, offset = struct.pack("<HHH", 0, 1, len(SIZES)), 6 + 16 * len(SIZES)
    for size, picture in zip(SIZES, pictures):
        header += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(picture), offset)
        offset += len(picture)
    (folder / "rdp-rust.ico").write_bytes(header + b"".join(pictures))
    (folder / "rdp-rust.png").write_bytes(pictures[-1])
    logo = svg.replace("<svg ", '<svg x="68" y="218" width="192" height="192" ', 1)
    panel = (
        '<svg xmlns="http://www.w3.org/2000/svg" width="328" height="628">'
        '<rect width="328" height="628" fill="#1a1a1e"/>'
        f'{logo}</svg>'
    )
    (folder.parent / "installer/wizard.png").write_bytes(bytes(resvg_py.svg_to_bytes(svg_string=panel)))


if __name__ == "__main__":
    main()

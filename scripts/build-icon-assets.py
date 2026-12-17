#!/usr/bin/env python3
"""从 TypeInput 主图标 PNG 生成各尺寸图标资产。

依赖 Pillow。默认输入为 assets/typeinput-icon.png（1024×1024，Gemini 生成并裁切），
输出 logo.png、installer.ico、wind_tsf/res/wind_input.ico、pic/logo.png 与
wind_input/apps/panel/assets/icon_64.rgba。assets/typeinput-icon.svg 是同一造型的
可编辑矢量参考稿；位图主文件仍是 typeinput-icon.png。
"""

from __future__ import annotations

import argparse
from pathlib import Path

from PIL import Image

ICO_SIZES = [(256, 256), (128, 128), (96, 96), (64, 64), (48, 48), (40, 40), (32, 32), (24, 24), (20, 20), (16, 16)]


def squared_icon(source: Image.Image, size: int) -> Image.Image:
    alpha = source.getchannel("A")
    bbox = alpha.point(lambda a: 255 if a > 8 else 0).getbbox()
    if bbox:
        source = source.crop(bbox)
    side = max(source.size)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(source, ((side - source.width) // 2, (side - source.height) // 2))
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=root / "assets" / "typeinput-icon.png")
    args = parser.parse_args()
    image = Image.open(args.source).convert("RGBA")
    master = squared_icon(image, 1024)
    master.save(root / "assets" / "typeinput-icon.png", optimize=True)
    squared_icon(image, 144).save(root / "assets" / "logo.png", optimize=True)
    squared_icon(image, 256).save(root / "assets" / "installer.ico", format="ICO", sizes=ICO_SIZES)
    squared_icon(image, 256).save(root / "wind_tsf" / "res" / "wind_input.ico", format="ICO", sizes=ICO_SIZES)
    squared_icon(image, 512).save(root / "pic" / "logo.png", optimize=True)
    raw = squared_icon(image, 64).tobytes()
    assert len(raw) == 64 * 64 * 4
    (root / "wind_input" / "apps" / "panel" / "assets" / "icon_64.rgba").write_bytes(raw)
    print("图标资产已更新")


if __name__ == "__main__":
    main()

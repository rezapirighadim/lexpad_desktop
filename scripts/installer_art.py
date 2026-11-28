"""Draws the installers' pictures from the Lexpad mark (v3), the same mark scripts/icons.py draws.

  src-tauri/installer/dmg-background.png    the .dmg's Finder window (tauri.macos.conf.json,
                                            bundle.macOS.dmg): 660 x 400 pt, drawn at 2x
                                            (1320 x 800 px) and marked 144 dpi, so Finder
                                            shows it 660 x 400 pt and sharp on Retina. An
                                            arrow from where Lexpad's icon sits to where
                                            Applications sits (DMG_APP, DMG_APPS), and one
                                            line saying what to do. Finder draws the two
                                            icons and their names itself. The window's size
                                            and the icons' places are read from that config.
  src-tauri/installer/nsis-header.bmp       the Windows installer's page header, 150 x 57
                                            (NSIS Modern UI puts it at the left of the white
                                            header, the page title to its right)
  src-tauri/installer/nsis-sidebar.bmp      its Welcome and Finish pages' picture, 164 x 314
  src-tauri/installer/wix-banner.bmp        the .msi's banner, 493 x 58 (WiX draws the page
                                            title over its left part, so the mark is at the right)
  src-tauri/installer/wix-dialog.bmp        the .msi's Welcome and Finish background, 493 x 312
                                            (the picture fills the left 164 px; WiX writes on
                                            the white rest)

Windows reads 24-bit BMP only here, at 1x (the installers scale them themselves).

Run: python3 scripts/installer_art.py            (pnpm installer-art)
     python3 scripts/installer_art.py --preview  also writes docs/screenshots/installer-art.png
Needs Pillow; the face is the app's own Schibsted Grotesk (src/assets/fonts).
"""
import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

sys.dont_write_bytecode = True  # no __pycache__ beside the scripts
sys.path.insert(0, str(Path(__file__).resolve().parent))
import icons  # noqa: E402  (the mark's geometry and drawing, one source)

ROOT = icons.ROOT
OUT = ROOT / 'src-tauri' / 'installer'
FONT = ROOT / 'src' / 'assets' / 'fonts' / 'schibsted-grotesk-latin.woff2'

# The app's tokens (src/styles/tokens.css, light) and the icon's own green.
BG = (0xF2, 0xF7, 0xF3)
FG = (0x13, 0x22, 0x18)
DIM = (0x51, 0x5E, 0x55)
# The arrow: between --line2 and --dim2, quiet but plain on the light ground.
ARROW = (0x9A, 0xA8, 0x9E)
WHITE = (0xFF, 0xFF, 0xFF)

# The .dmg window, in points, and where Finder puts the two icons: read from
# tauri.macos.conf.json (bundle.macOS.dmg), the one place they are set, so the
# arrow is always drawn between those two centres. Finder draws icons 128 pt.
_DMG = json.loads((ROOT / 'src-tauri' / 'tauri.macos.conf.json').read_text())['bundle']['macOS']['dmg']
DMG_SIZE = (_DMG['windowSize']['width'], _DMG['windowSize']['height'])
DMG_APP = (_DMG['appPosition']['x'], _DMG['appPosition']['y'])
DMG_APPS = (_DMG['applicationFolderPosition']['x'], _DMG['applicationFolderPosition']['y'])
DMG_ICON = 128
DMG_SCALE = 2
DMG_LINE = 'Drag Lexpad to Applications'

SS = 4  # supersampling for the 1x Windows pictures


def face(px: float, weight: int) -> ImageFont.FreeTypeFont:
    f = ImageFont.truetype(str(FONT), round(px))
    f.set_variation_by_axes([weight])
    return f


def mark_tile(px: int) -> Image.Image:
    """The app's green rounded square with the white mark, as Windows draws the app icon."""
    return icons.tile(icons.load_mark(icons.MARK), px, 0.22)


def white_mark(px_h: int) -> Image.Image:
    """The mark alone in white on transparent, `px_h` pixels tall (inked height)."""
    mark = icons.load_mark(icons.MARK)
    bx0, by0, bx1, by1 = icons.mark_bbox(mark, 1.0)
    scale = px_h * icons.SS / (by1 - by0)
    w, h = round((bx1 - bx0) * scale) + 2 * icons.SS, round(px_h * icons.SS) + 2 * icons.SS
    mask = icons.mark_mask(mark, (w, h), scale, icons.SS - bx0 * scale, icons.SS - by0 * scale)
    img = Image.new('RGBA', (w, h), (0, 0, 0, 0))
    img.paste(Image.new('RGBA', img.size, WHITE + (255,)), (0, 0), mask)
    return img.resize((w // icons.SS, h // icons.SS), Image.LANCZOS)


def centred_text(d: ImageDraw.ImageDraw, cx: float, y: float, text: str, font, fill) -> None:
    box = d.textbbox((0, 0), text, font=font)
    d.text((cx - (box[2] - box[0]) / 2 - box[0], y - box[1]), text, font=font, fill=fill)


def arrow(d: ImageDraw.ImageDraw, x0: float, x1: float, y: float, width: float, head: float, fill) -> None:
    """A plain arrow pointing right, round ends, like the app's own icons."""
    r = width / 2
    d.line([(x0, y), (x1, y)], fill=fill, width=round(width))
    for (ax, ay), (bx, by) in (((x1 - head, y - head), (x1, y)), ((x1 - head, y + head), (x1, y))):
        d.line([(ax, ay), (bx, by)], fill=fill, width=round(width))
    for px, py in ((x0, y), (x1, y), (x1 - head, y - head), (x1 - head, y + head)):
        d.ellipse([px - r, py - r, px + r, py + r], fill=fill)


def dmg_background() -> Image.Image:
    k = DMG_SCALE * SS
    w, h = DMG_SIZE[0] * k, DMG_SIZE[1] * k
    img = Image.new('RGB', (w, h), BG)
    d = ImageDraw.Draw(img)
    # The arrow from Lexpad's icon to Applications, with air round both icons.
    gap = 26
    x0 = (DMG_APP[0] + DMG_ICON / 2 + gap) * k
    x1 = (DMG_APPS[0] - DMG_ICON / 2 - gap) * k
    arrow(d, x0, x1, DMG_APP[1] * k, 3 * k, 11 * k, ARROW)
    # One line above the icons: what to do.
    centred_text(d, w / 2, 58 * k, DMG_LINE, face(19 * k, 650), FG)
    out = img.resize((DMG_SIZE[0] * DMG_SCALE, DMG_SIZE[1] * DMG_SCALE), Image.LANCZOS)
    return out


def nsis_header() -> Image.Image:
    """150 x 57: the mark's tile and "Lexpad" on the header's white."""
    w, h = 150 * SS, 57 * SS
    img = Image.new('RGB', (w, h), WHITE)
    tile = mark_tile(34 * SS)
    img.paste(tile, (14 * SS, (h - tile.height) // 2), tile)
    d = ImageDraw.Draw(img)
    f = face(18 * SS, 700)
    box = d.textbbox((0, 0), 'Lexpad', font=f)
    d.text((56 * SS - box[0], h / 2 - (box[1] + box[3]) / 2), 'Lexpad', font=f, fill=FG)
    return img.resize((150, 57), Image.LANCZOS)


def sidebar(width: int, height: int) -> Image.Image:
    """The Welcome and Finish pages' picture: the icon's green, the white mark and the name."""
    w, h = width * SS, height * SS
    img = Image.new('RGB', (w, h), icons.load_mark(icons.MARK)['background'][:3])
    mark = white_mark(64 * SS)
    top = round(h * 0.36 - mark.height / 2)
    img.paste(mark, ((w - mark.width) // 2, top), mark)
    d = ImageDraw.Draw(img)
    centred_text(d, w / 2, top + mark.height + 18 * SS, 'Lexpad', face(22 * SS, 700), WHITE)
    return img.resize((width, height), Image.LANCZOS)


def wix_banner() -> Image.Image:
    """493 x 58: white, the tile at the right end (WiX writes the title on the left)."""
    w, h = 493 * SS, 58 * SS
    img = Image.new('RGB', (w, h), WHITE)
    tile = mark_tile(38 * SS)
    img.paste(tile, (w - 12 * SS - tile.width, (h - tile.height) // 2), tile)
    return img.resize((493, 58), Image.LANCZOS)


def wix_dialog() -> Image.Image:
    """493 x 312: the sidebar picture in the left 164 px, white where WiX writes."""
    img = Image.new('RGB', (493, 312), WHITE)
    img.paste(sidebar(164, 312), (0, 0))
    return img


def write() -> dict[str, Image.Image]:
    OUT.mkdir(parents=True, exist_ok=True)
    made = {
        'dmg-background.png': dmg_background(),
        'nsis-header.bmp': nsis_header(),
        'nsis-sidebar.bmp': sidebar(164, 314),
        'wix-banner.bmp': wix_banner(),
        'wix-dialog.bmp': wix_dialog(),
    }
    for name, img in made.items():
        if name.endswith('.png'):
            img.save(OUT / name, dpi=(72 * DMG_SCALE, 72 * DMG_SCALE), optimize=True)
        else:
            img.convert('RGB').save(OUT / name, format='BMP')
    return made


def preview(made: dict[str, Image.Image]) -> None:
    """Every picture on one sheet, each at its real pixels (the .dmg's at 2x)."""
    gap = 24
    items = list(made.values())
    width = max(i.width for i in items) + 2 * gap
    height = sum(i.height for i in items) + gap * (len(items) + 1)
    sheet = Image.new('RGB', (width, height), (128, 128, 128))
    y = gap
    for i in items:
        sheet.paste(i.convert('RGB'), (gap, y))
        y += i.height + gap
    out = ROOT / 'docs' / 'screenshots'
    out.mkdir(parents=True, exist_ok=True)
    sheet.save(out / 'installer-art.png')


if __name__ == '__main__':
    pictures = write()
    if '--preview' in sys.argv:
        preview(pictures)
    for n in pictures:
        print(OUT / n)

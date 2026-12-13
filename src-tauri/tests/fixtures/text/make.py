"""Draws the three test photos for text_read.rs (package DK6): a page of English
on a desk, slightly turned; a page of German, stored sideways with an EXIF turn
(the reader must read it upright); a page of Japanese. Run once with Pillow:
    python3 -I make.py
The pictures are committed; this file says how they were made."""
import os
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
LATIN = "/System/Library/Fonts/Supplemental/Georgia.ttf"
JAPANESE = "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"


def page(lines, font_path, size, width=1000, height=640):
    font = ImageFont.truetype(font_path, size)
    paper = Image.new("RGB", (width, height), (250, 248, 242))
    draw = ImageDraw.Draw(paper)
    y = 70
    for line in lines:
        draw.text((70, y), line, font=font, fill=(28, 28, 30))
        y += int(size * 1.9)
    desk = Image.new("RGB", (width + 240, height + 240), (96, 84, 72))
    desk.paste(paper, (120, 120))
    return desk


english = page(
    ["The quick brown fox jumps over", "the lazy dog near the river bank.", "Reading every morning helps."],
    LATIN, 52,
).rotate(3, resample=Image.BICUBIC, expand=False, fillcolor=(96, 84, 72))
english.save(os.path.join(HERE, "english.png"))

german = page(
    ["Der Zug fährt um acht Uhr ab.", "Wir trinken Kaffee am Bahnhof.", "Schöne Grüße aus München!"],
    LATIN, 52,
)
# Stored turned a quarter to the left; EXIF orientation 6 says "turn right to show".
sideways = german.transpose(Image.ROTATE_90)
exif = Image.Exif()
exif[0x0112] = 6
sideways.save(os.path.join(HERE, "german.jpg"), quality=90, exif=exif.tobytes())

japanese = page(["今日は天気がいいです。", "駅で友達に会いました。", "日本語を毎日勉強します。"], JAPANESE, 56)
japanese.save(os.path.join(HERE, "japanese.png"))

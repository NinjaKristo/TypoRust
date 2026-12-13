# Regenerate: python scripts/make_icon.py assets
# Draws the typorust icon from geometric shapes only (no font files used).
import sys
from PIL import Image, ImageDraw
out = sys.argv[1]
S = 2048
im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(im)
blue = (47, 111, 214, 255)
white = (255, 255, 255, 255)
rust = (232, 106, 46, 255)
m = 96
d.rounded_rectangle([m, m, S - m, S - m], radius=400, fill=blue)
# "T": crossbar + stem
d.rectangle([420, 520, 1180, 700], fill=white)
d.rectangle([710, 520, 890, 1540], fill=white)
# "r": stem + shoulder (quarter ring)
d.rectangle([1130, 960, 1300, 1540], fill=white)
d.arc([1130, 960, 1690, 1520], 180, 292, fill=white, width=170)
# rust dot
d.ellipse([1520, 1360, 1700, 1540], fill=rust)
# (master image kept in memory only)
big = im.resize((512, 512), Image.LANCZOS)
big.save(out + "/icon.png")
im.resize((256, 256), Image.LANCZOS).save(out + "/icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
open(out + "/icon_64.rgba", "wb").write(im.resize((64, 64), Image.LANCZOS).tobytes())

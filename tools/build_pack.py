"""Build a character pack's derived data: the 256x256 network input image.
Rust and Python both read source_256.png so they start from identical pixels."""
import argparse, cv2
from pathlib import Path
import lp_common as C
ap = argparse.ArgumentParser(); ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json")); a = ap.parse_args()
ch = C.load_character(a.character); d = Path(a.character).parent
src = C.crop_source(ch, d)
x = cv2.resize(src, (256, 256), interpolation=cv2.INTER_AREA)
cv2.imwrite(str(d / "source_256.png"), cv2.cvtColor(x, cv2.COLOR_RGB2BGR)); print("wrote", d / "source_256.png")

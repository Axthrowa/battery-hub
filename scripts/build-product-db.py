# Copyright (c) 2026 AxthrowA. All rights reserved.
"""Build the product picture database.

For every brand in CATALOGS, list that brand's current wireless mice,
keyboards, headsets, earbuds, speakers and controllers from its own store,
and pick each product's best picture (one per colour) on the brand's own
site: a studio shot of the product alone, at the angle of the reference
pictures in scripts/reference. The pictures stay on the maker's site; the
app fetches one the first time a card needs it. Written:

    public/product-images.json
        [{brand, name, image, source, colors: [{name, image}]}]

`image` is the default picture's address (black where there is one);
`colors` lists every colour the store shows, when there are two or more.
Only the user's own cut-outs (OVERRIDES) ship with the app, as
public/products/<brand>/<product>[--<colour>].webp, named by `file`, which
wins over `image`.

Run from the repository root:  python scripts/build-product-db.py [brand ...]
`--dedupe` only folds identical pictures together, without fetching anything.
Needs Pillow and NumPy. Only the brands' own hosts are fetched; nothing is
bypassed.
"""

from __future__ import annotations

import io
import json
import re
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "public" / "products"
INDEX = ROOT / "public" / "product-images.json"
UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130 Safari/537.36 BatteryHub-catalog"
MAX_SIDE = 256
MAX_BYTES = 35_000  # larger pictures are reduced to a 256-colour palette
MAX_COLOURS = 8

KIND = re.compile(r"\b(mouse|mice|keyboards?|headsets?|headphones?|earbuds?|in-ear|speakers?|controllers?|gamepads?)\b", re.I)
WIRELESS = re.compile(r"wireless|bluetooth|2\.4|tri-mode|trimode|lightspeed|hyperspeed|slipstream|earbuds|speaker|\b8k\b|\b4k\b", re.I)
NOT_A_DEVICE = re.compile(
    r"keycaps?|switch(es)? pack|\bswitches\b|skates?|\bgrips?\b|mouse ?pads?|desk ?mats?|cables?\b(?! ?-?free)|\bcords?\b|knob|"
    r"accessor|\bparts?\b|replacement|dongle|receiver|bundle|ear ?pads?|cushions?|headband|wrist|dust|protection|skins?\b|"
    r"refurb|3d print|gift card|feet|tape|sticker|\bcovers?\b|coiled|\bplates?\b|\bpcb\b|stabili|lube|mileage|warranty|"
    r"carrying|pouch|travel case|\bpairs? of\b|\s\+\s|gift set|\bstand\b|mount|adapter|charger|charging pad|battery pack|tips\b|\bboom\b|\bmic\b(?!ro)",
    re.I,
)
# Stores keep unlisted test products ("Pulsar [TEST] Xlite v3").
TEST_PRODUCT = re.compile(r"\[test\]|^test\b", re.I)
COLOUR_WORDS = (
    r"black|white|pink|blue|red|green|grey|gray|silver|carbon|purple|yellow|orange|mint|lilac|lavender|frost|cream|beige|"
    r"navy|gold|cyan|teal|brown|ivory|sakura|graphite|steel|slate|charcoal|midnight|arctic|mercury|quartz|camo|clear|"
    r"transparent|translucent|aqua|coral|peach|rose|olive|sand|khaki|magenta|violet"
)
COLOUR = re.compile(rf"\b({COLOUR_WORDS})\b", re.I)


def http(url: str, data: bytes | None = None, headers: dict | None = None, timeout: int = 30) -> bytes | None:
    request = urllib.request.Request(url, data=data, headers={"User-Agent": UA, **(headers or {})})
    for attempt in range(5):
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return response.read()
        except urllib.error.HTTPError as err:
            # Shopify limits a whole address across every store it hosts and
            # says how long to wait.
            if err.code == 429 and attempt < 4:
                wait = err.headers.get("Retry-After", "")
                time.sleep(min(90, int(wait) if wait.isdigit() else 10 * (attempt + 1)))
                continue
            return None
        except Exception:
            if attempt < 2:
                time.sleep(1)
                continue
            return None
    return None


def text(url: str, **kw) -> str:
    body = http(url, **kw)
    return body.decode("utf-8", "replace") if body else ""


def slug(value: str) -> str:
    return re.sub(r"-+", "-", re.sub(r"[^a-z0-9]+", "-", value.lower())).strip("-")[:90]


def wanted(name: str, kind_hint: str = "", evidence: str = "") -> bool:
    """A wireless device by its name and type; `evidence` (store tags) can
    only show it is one, never rule it out."""
    both = f"{kind_hint} {name} {evidence}"
    if TEST_PRODUCT.search(name):
        return False
    if NOT_A_DEVICE.search(re.split(r"\bwith\b", name, maxsplit=1)[0]):
        return False
    # Store types are sometimes wrong ("shipping-protection" on a mouse):
    # they rule a product out only when its name does not say what it is.
    if NOT_A_DEVICE.search(kind_hint) and not KIND.search(name):
        return False
    if re.search(r"\bwired\b", name, re.I) and not re.search(r"wireless|bluetooth|tri-?mode|2\.4", name, re.I):
        return False
    return bool(KIND.search(both)) and bool(WIRELESS.search(both))


def family(name: str) -> str:
    """The product without its colour or edition, to keep one entry each."""
    base = re.split(r"\s[-–|]\s|\(", name)[0]
    # "Acid Rewind Edition X2H Mini" is an X2H Mini in other colours.
    after = re.split(r"\bedition\b", base, flags=re.I)[-1].strip()
    if re.search(r"\bedition\b", base, re.I) and len(after.split()) >= 2:
        base = after
    return slug(COLOUR.sub("", base))


def colour_in(text_: str) -> str | None:
    """The colour a name or file name spells out, if any."""
    found = COLOUR.findall(text_.replace("_", " ").replace("-", " "))
    return " ".join(dict.fromkeys(w.title() for w in found)) or None


# --------------------------------------------------------------------------
# Pictures


def _dilate(mask: np.ndarray) -> np.ndarray:
    grown = mask.copy()
    grown[1:] |= mask[:-1]
    grown[:-1] |= mask[1:]
    grown[:, 1:] |= mask[:, :-1]
    grown[:, :-1] |= mask[:, 1:]
    return grown


def cut_background(picture: Image.Image) -> Image.Image:
    """Make a plain light studio background transparent.

    Only when the border is one light colour. The background is flooded in
    from the edges, and only across flat pixels: a white product on white
    still has a faint outline, and the flood stops there instead of leaking
    into the product."""
    a = np.asarray(picture.convert("RGBA")).copy()
    h, w = a.shape[:2]
    border = np.concatenate([a[0], a[-1], a[:, 0], a[:, -1]])
    if (border[:, 3] < 16).mean() > 0.5:
        return picture  # already cut out
    bg = np.median(border[:, :3], axis=0)
    if bg.min() < 200:
        return picture  # a scene, not a studio shot
    dist = np.abs(a[:, :, :3].astype(int) - bg).max(axis=2)
    tolerance = 14
    near = dist <= tolerance
    edge = np.zeros_like(near)
    edge[0, :] = edge[-1, :] = True
    edge[:, 0] = edge[:, -1] = True
    if near[edge].mean() < 0.85:
        return picture
    # Local contrast, after a light blur so JPEG noise does not count as an edge.
    luma = np.asarray(picture.convert("L").filter(ImageFilter.GaussianBlur(0.8))).astype(int)
    step_x = np.abs(luma[:, 1:] - luma[:, :-1])
    step_y = np.abs(luma[1:] - luma[:-1])
    contrast = np.zeros_like(luma)
    contrast[:, 1:] = np.maximum(contrast[:, 1:], step_x)
    contrast[:, :-1] = np.maximum(contrast[:, :-1], step_x)
    contrast[1:] = np.maximum(contrast[1:], step_y)
    contrast[:-1] = np.maximum(contrast[:-1], step_y)
    passable = near & (contrast <= 3)
    mask = passable & edge
    while True:
        grown = _dilate(mask) & passable
        if (grown == mask).all():
            break
        mask = grown
    alpha = a[:, :, 3].astype(int)
    alpha[mask] = 0
    ring = _dilate(mask) & ~mask
    soft = np.clip(dist * 255 // (tolerance * 2), 0, 255)
    alpha[ring] = np.minimum(alpha[ring], soft[ring])
    a[:, :, 3] = alpha.astype(np.uint8)
    out = Image.fromarray(a, "RGBA")
    box = out.getchannel("A").point(lambda v: 255 if v > 8 else 0).getbbox()
    if box:
        pad = 4
        out = out.crop((max(0, box[0] - pad), max(0, box[1] - pad), min(w, box[2] + pad), min(h, box[3] + pad)))
    return out


def _components(mask: np.ndarray) -> tuple[np.ndarray, list[int]]:
    """Connected regions of `mask`: a label per pixel (0 = none) and each
    region's size, largest first by label order of discovery."""
    labels = np.zeros(mask.shape, dtype=np.int32)
    sizes: list[int] = []
    h, w = mask.shape
    for y, x in zip(*np.nonzero(mask)):
        if labels[y, x]:
            continue
        label = len(sizes) + 1
        stack, size = [(y, x)], 0
        labels[y, x] = label
        while stack:
            cy, cx = stack.pop()
            size += 1
            for ny, nx in ((cy - 1, cx), (cy + 1, cx), (cy, cx - 1), (cy, cx + 1)):
                if 0 <= ny < h and 0 <= nx < w and mask[ny, nx] and not labels[ny, nx]:
                    labels[ny, nx] = label
                    stack.append((ny, nx))
        sizes.append(size)
    return labels, sizes


def _ml_session():
    """The background-removal model (rembg, isnet-general-use), loaded once;
    None when rembg is not installed and the plain cut has to do."""
    global _SESSION
    if _SESSION is None:
        try:
            from rembg import new_session

            _SESSION = new_session("isnet-general-use")
        except Exception:
            _SESSION = False
    return _SESSION or None


_SESSION = None


def _studio(picture: Image.Image) -> bool:
    """A product shot on a plain backdrop, not a scene or an infographic."""
    a = np.asarray(picture.convert("RGB")).astype(int)
    border = np.concatenate([a[0], a[-1], a[:, 0], a[:, -1]])
    centre = np.median(border, axis=0)
    return (np.abs(border - centre).max(axis=1) <= 24).mean() >= 0.9


def _cut(picture: Image.Image) -> Image.Image:
    session = _ml_session()
    if session is None:
        return cut_background(picture)
    from rembg import remove

    return remove(picture, session=session)


def isolate(picture: Image.Image, keep_all: bool) -> tuple[Image.Image, int, int]:
    """Keep the product alone, like a cut-out photo of it.

    A dock, box or wrist rest standing apart from the product, or joined to
    it only by a thin glow or cable, is dropped: the mask is eroded step by
    step until it splits into a main piece and a sizeable second one, and the
    largest piece is grown back. Thin parts of the product itself (a mic
    boom) only ever break off as small bits, which are kept. Earbuds
    (`keep_all`) keep their case. Returns the picture, the erosion it took
    (0 = none) and how many sizeable pieces are left."""
    small = picture.copy()
    small.thumbnail((160, 160))
    alpha = np.asarray(small.getchannel("A")) > 32
    labels, sizes = _components(alpha)
    if not sizes:
        return picture, 0, 0
    largest = max(sizes)
    pieces = sum(size >= largest * 0.04 for size in sizes)
    if keep_all:
        return picture, 0, pieces
    for erosion in (0, 2, 4, 6):
        mask = alpha
        if erosion:
            mask = np.asarray(Image.fromarray((alpha * 255).astype(np.uint8)).filter(ImageFilter.MinFilter(erosion * 2 + 1))) > 0
        labels, sizes = _components(mask)
        if len(sizes) < 2:
            continue
        order = sorted(range(len(sizes)), key=lambda i: -sizes[i])
        first, second = sizes[order[0]], sizes[order[1]]
        if second < first * 0.15 or first < second * 1.6:
            continue
        keep = labels == order[0] + 1
        grown = Image.fromarray((keep * 255).astype(np.uint8)).filter(ImageFilter.MaxFilter(erosion * 2 + 3))
        keep = (np.asarray(grown) > 0) & alpha
        full = Image.fromarray((keep * 255).astype(np.uint8)).resize(picture.size, Image.NEAREST)
        full = np.asarray(full.filter(ImageFilter.MaxFilter(5))) > 0
        a = np.asarray(picture).copy()
        a[:, :, 3] = np.where(full, a[:, :, 3], 0)
        return Image.fromarray(a, "RGBA"), erosion, 1
    # Specks and stray reflections are dropped all the same.
    if pieces < len(sizes):
        keep = np.isin(_components(alpha)[0], [i + 1 for i, s in enumerate(_components(alpha)[1]) if s >= largest * 0.04])
        full = np.asarray(Image.fromarray((keep * 255).astype(np.uint8)).resize(picture.size, Image.NEAREST).filter(ImageFilter.MaxFilter(5))) > 0
        a = np.asarray(picture).copy()
        a[:, :, 3] = np.where(full, a[:, :, 3], 0)
        picture = Image.fromarray(a, "RGBA")
    return picture, 0, pieces


def _crop(picture: Image.Image) -> Image.Image | None:
    box = picture.getchannel("A").point(lambda v: 255 if v > 8 else 0).getbbox()
    if not box:
        return None
    w, h = picture.size
    return picture.crop((max(0, box[0] - 4), max(0, box[1] - 4), min(w, box[2] + 4), min(h, box[3] + 4)))


# Rough colour of each colour word, to tell which gallery shot shows which colour.
COLOUR_RGB = {
    "black": (30, 30, 32), "white": (236, 236, 236), "grey": (128, 128, 128), "gray": (128, 128, 128),
    "silver": (190, 190, 195), "graphite": (70, 70, 74), "carbon": (45, 45, 48), "charcoal": (55, 55, 58),
    "blue": (50, 110, 210), "navy": (30, 40, 90), "cyan": (90, 210, 220), "aqua": (100, 210, 210),
    "teal": (40, 150, 150), "mint": (160, 225, 200), "green": (60, 170, 80), "olive": (110, 120, 60),
    "red": (200, 40, 40), "pink": (240, 150, 180), "rose": (230, 120, 150), "magenta": (200, 50, 150),
    "purple": (130, 70, 180), "lilac": (190, 160, 220), "lavender": (190, 170, 230), "violet": (140, 90, 200),
    "orange": (240, 120, 40), "peach": (245, 180, 150), "coral": (240, 120, 100), "yellow": (240, 210, 60),
    "gold": (210, 170, 80), "brown": (120, 80, 50), "beige": (220, 205, 175), "cream": (240, 232, 210),
    "sand": (215, 195, 160), "ivory": (240, 236, 222), "khaki": (190, 180, 130), "frost": (220, 230, 240),
}


def colour_rgb(name: str | None) -> tuple[int, int, int] | None:
    words = [w for w in re.split(r"[^a-z]+", (name or "").lower()) if w in COLOUR_RGB]
    if not words:
        return None
    return tuple(int(np.mean([COLOUR_RGB[w][i] for w in words])) for i in range(3))


def dominant_rgb(picture: Image.Image) -> tuple[int, int, int] | None:
    """The median colour of the product's own pixels."""
    a = np.asarray(picture.convert("RGBA"))
    solid = a[:, :, 3] > 200
    if solid.sum() < 50:
        return None
    return tuple(int(v) for v in np.median(a[:, :, :3][solid], axis=0))


class Shot:
    """One processed picture: the encoded cut-out, its colour, its score and
    the address it came from."""

    def __init__(self, data: bytes, quality: tuple, rgb):
        self.data = data
        self.quality = quality
        self.rgb = rgb
        self.url = ""


def process(image_bytes: bytes, keep_all: bool = False, kind: str = "") -> Shot | None:
    """The picture cut out to the product alone, as a transparent WebP, with
    how good a card picture it is: a studio shot, of a single product, that
    needed no prying apart — higher is better."""
    try:
        picture = Image.open(io.BytesIO(image_bytes))
        picture.load()
    except Exception:
        return None
    picture = picture.convert("RGBA")
    picture.thumbnail((MAX_SIDE * 2, MAX_SIDE * 2), Image.LANCZOS)
    studio = _studio(picture)
    cut = _cut(picture)
    cut, erosion, pieces = isolate(cut, keep_all)
    cut = _crop(cut)
    if cut is None:
        return None
    # A cut that left a thin sliver is a failed one.
    if min(cut.size) < 24:
        return None
    # A cut that is an almost solid, squarish rectangle is a panel — an
    # infographic, a screenshot, the box — not the product. (Keyboards are
    # solid too, but wide.)
    filled = np.asarray(cut.getchannel("A")) > 128
    tight = filled[filled.any(axis=1)][:, filled.any(axis=0)]
    straight = sum(edge.mean() > 0.85 for edge in (tight[0], tight[-1], tight[:, 0], tight[:, -1])) if tight.size else 0
    aspect = cut.size[0] / cut.size[1]
    panel = (filled.mean() > 0.9 or straight >= 3) and 0.45 < aspect < 2.2
    # The angle of the user's reference pictures (scripts/reference): how
    # close the cut-out's outline is to a reference of the same kind, 0–10.
    angle = reference_likeness(cut, kind)
    quality = (int(studio and not panel), int(not panel and (pieces == 1 or keep_all)), angle, -erosion)
    rgb = dominant_rgb(cut)
    cut.thumbnail((MAX_SIDE, MAX_SIDE), Image.LANCZOS)
    return Shot(_encode(cut), quality, rgb)


BEST_QUALITY = (1, 1, 10, 0)
# Close enough to the reference angle to stop looking at further shots.
GOOD_LIKENESS = 8


def good_enough(quality: tuple) -> bool:
    return quality[0] == 1 and quality[1] == 1 and quality[2] >= GOOD_LIKENESS and quality[3] == 0


REFERENCE_DIR = Path(__file__).resolve().parent / "reference"
SILHOUETTE = 64


def silhouette(picture: Image.Image) -> np.ndarray | None:
    """The product's outline, cropped and centred in a square, keeping its
    proportions: comparable between pictures of any size."""
    alpha = picture.convert("RGBA").getchannel("A")
    box = alpha.point(lambda v: 255 if v > 64 else 0).getbbox()
    if not box:
        return None
    shape = alpha.crop(box)
    scale = SILHOUETTE / max(shape.size)
    shape = shape.resize((max(1, round(shape.size[0] * scale)), max(1, round(shape.size[1] * scale))))
    square = Image.new("L", (SILHOUETTE, SILHOUETTE), 0)
    square.paste(shape, ((SILHOUETTE - shape.size[0]) // 2, (SILHOUETTE - shape.size[1]) // 2))
    return np.asarray(square) > 64


def _load_references() -> dict[str, list[np.ndarray]]:
    """Reference outlines by kind (file names start with it: mouse-…), each
    also mirrored, since a product facing the other way is the same angle."""
    found: dict[str, list[np.ndarray]] = {}
    for file in sorted(REFERENCE_DIR.glob("*.png")) if REFERENCE_DIR.exists() else []:
        shape = silhouette(Image.open(file))
        if shape is not None:
            found.setdefault(file.name.split("-", 1)[0], []).extend([shape, shape[:, ::-1]])
    return found


REFERENCES = _load_references()


def reference_likeness(picture: Image.Image, kind: str) -> int:
    """0–10: how much the outline overlaps the nearest reference of its kind
    (10 for kinds without one)."""
    refs = REFERENCES.get(kind)
    if not refs:
        return 10
    shape = silhouette(picture)
    if shape is None:
        return 0
    best = max((shape & ref).sum() / max(1, (shape | ref).sum()) for ref in refs)
    return int(round(best * 10))


# Lossless WebP: measured on the whole database it is a quarter smaller than
# the optimised PNGs it replaced, pixel for pixel the same, and smaller than
# lossy WebP at quality 90 too, which also blurred the palette pictures.
WEBP = dict(lossless=True, quality=100, method=6)


def _encode(picture: Image.Image) -> bytes:
    out = io.BytesIO()
    picture.save(out, "WEBP", **WEBP)
    if out.tell() > MAX_BYTES:
        out = io.BytesIO()
        picture.quantize(256, method=Image.Quantize.FASTOCTREE).convert("RGBA").save(out, "WEBP", **WEBP)
    return out.getvalue()


def og_image(html: str) -> str | None:
    for prop in ("og:image", "og:image:secure_url", "og:image:url"):
        found = re.search(rf'property="{re.escape(prop)}"\s+content="([^"]+)"', html)
        if found:
            url = found.group(1).replace("&amp;", "&")
            return "https:" + url if url.startswith("//") else url
    return None


def sized(url: str) -> str:
    if "cdn.shopify.com/" in url or "/cdn/shop/" in url:
        url = re.sub(r"([?&])width=\d+", r"\1", url)
        return url + ("&" if "?" in url else "?") + "width=640"
    if "images.ctfassets.net/" in url:
        return url.split("?")[0] + "?w=640&fm=png"
    if "assets.corsair.com/image/upload/" in url:
        head, tail = url.split("assets.corsair.com/image/upload/", 1)
        first, _, rest = tail.partition("/")
        if "_" in first and not first.startswith("v"):
            tail = rest
        return f"{head}assets.corsair.com/image/upload/w_640/{tail}"
    return url


# --------------------------------------------------------------------------
# Catalogues: each yields (name, image url or None, page url, colour or None).
# Colours of one product come as separate items with the same name family.


GALLERY = "<gallery>"  # marks a product's other shots, not a colour


def shopify(host: str, brand_word: str):
    def run():
        for page in range(1, 20):
            body = http(f"https://{host}/products.json?limit=250&page={page}")
            if not body:
                return
            products = json.loads(body).get("products", [])
            if not products:
                return
            for product in products:
                title = product.get("title", "").strip()
                tags = " ".join(t for t in product.get("tags", []) if len(t) < 30)
                if not wanted(title, product.get("product_type", ""), tags):
                    continue
                images = product.get("images") or []
                if not images:
                    continue
                title = title.split(" | ")[0].strip()
                name = title if brand_word.lower() in title.lower() else f"{brand_word} {title}"
                page_url = f"https://{host}/products/{product['handle']}"
                colours = shopify_colours(product)
                if not colours:
                    # The first studio shot of the product alone wins, so
                    # offer several of the store's pictures.
                    yield name, [image["src"] for image in images[:8]], page_url, None
                else:
                    # Other shots of the product, matched to its colours by
                    # what they show.
                    yield name, [image["src"] for image in images[:12]], page_url, GALLERY
                for colour, sources in colours:
                    yield name, sources, page_url, colour

    return run


def shopify_colours(product: dict) -> list[tuple[str, list[str]]]:
    """(colour, pictures) for each value of the product's colour option: the
    variant's own picture, then others tied to it or named after the colour."""
    options = product.get("options") or []
    # By name in any language ("Color", "颜色", "Renk"…), or by values that
    # are colour words.
    position = next(
        (o.get("position") for o in options if re.search(r"colou?r|colorway|style|edition|颜色|顏色|renk|farbe|couleur", o.get("name", ""), re.I)),
        None,
    ) or next(
        (o.get("position") for o in options if sum(bool(COLOUR.search(v)) for v in o.get("values", [])) >= 2),
        None,
    )
    if not position:
        return []
    images = product.get("images") or []
    out, seen = [], set()
    for variant in product.get("variants") or []:
        colour = (variant.get(f"option{position}") or "").strip()
        if not colour or colour.lower() in seen or len(colour) > 40:
            continue
        sources = [(variant.get("featured_image") or {}).get("src")]
        sources += [image["src"] for image in images if variant.get("id") in (image.get("variant_ids") or [])]
        words = [w for w in slug(colour).split("-") if len(w) > 2]
        sources += [
            image["src"] for image in images
            if words and all(w in slug(image["src"].rsplit("/", 1)[-1].split("?")[0]) for w in words)
        ]
        sources = list(dict.fromkeys(s for s in sources if s))[:4]
        if not sources:
            continue
        seen.add(colour.lower())
        out.append((colour, sources))
    return out if len(out) >= 2 else []


def razer():
    home = text("https://www.razer.com/")
    key = re.search(r'"algoliaApiKey":"([^"]+)"', home)
    app = re.search(r'"algoliaApplicationId":"([^"]+)"', home)
    site = re.search(r'data-site="([^"]+)"', home)
    if not (key and app and site):
        return
    body = http(
        f"https://{app.group(1)}-dsn.algolia.net/1/indexes/{site.group(1)}AlgoliaProductIndex/query",
        data=json.dumps({"query": "", "hitsPerPage": 1000}).encode(),
        headers={"Referer": "https://www.razer.com/", "X-Algolia-Application-Id": app.group(1), "X-Algolia-API-Key": key.group(1)},
    )
    for hit in json.loads(body or b"{}").get("hits", []):
        name = hit.get("Name_en_us", "")
        categories = " ".join(hit.get("allCategories", []) if isinstance(hit.get("allCategories"), list) else [str(hit.get("allCategories"))])
        kind = f"{categories} {hit.get('CATEGORY_en_us', '')}"
        if hit.get("refurbished") in (True, "true") or not re.search(r"mice|keyboard|headset|headphone|earbud|audio|controller|speaker", kind, re.I):
            continue
        if not wanted(name, kind + " wireless" if re.search(r"HyperSpeed|Pro|Wireless|Bluetooth|Barracuda|Hammerhead|Kaira|Nari|Leviathan|Wolverine|Kishi", name) else kind):
            continue
        image = hit.get("img-515Wx515H")
        if image and image.startswith("//"):
            image = "https:" + image
        # "Razer Viper V4 Pro - White": the colour follows the dash.
        base, _, variant = name.partition(" - ")
        colour = variant.strip() if variant and len(variant) <= 40 else None
        yield base.strip(), image, "https://www.razer.com" + hit.get("Url_en_us", ""), colour


def logitech_asset_score(path: str, words: list[str]) -> int:
    lower = path.lower()
    if not all(w in lower for w in words) or lower.endswith(".mp4") or "banner" in lower or "thumbnail" in lower:
        return -1
    score = 1 + 12 * ("gallery" in lower) + 4 * ("profile" in lower or "top-angle" in lower) + 2 * lower.endswith(".png")
    if any(w in lower for w in ("lifestyle", "in-the-box", "bottom", "feature")):
        score -= 16
    return score


LOGITECH_NOT_A_DEVICE = re.compile(
    r"refurb|cable|mouse-pad|mousepad|mat\b|jacket|keycaps|palm-rest|mount|wheel|pedal|shifter|racing|brake|clutch|gas|\brim\b|dd11|"
    r"spring|clamp|adapter|receiver|ear-pads|boom|case|base-station|transmitter|mixamp|webcam|power|module|g560|g213|g413|g512-x-palm"
)


def best_by_colour(candidates: list[tuple[int, str, str]]) -> list[tuple[str | None, str]]:
    """The best-scoring picture of each colour, from (score, file name, url)."""
    best: dict[str | None, tuple[int, str]] = {}
    for score, file, url in candidates:
        colour = colour_in(file)
        if colour not in best or score > best[colour][0]:
            best[colour] = (score, url)
    named = {c: v for c, v in best.items() if c}
    if len(named) >= 2:
        return [(c, url) for c, (_, url) in sorted(named.items(), key=lambda kv: -kv[1][0])][:MAX_COLOURS]
    top = max(best.values(), default=None)
    return [(None, top[1])] if top else []


def logitech():
    sitemap = text("https://www.logitechg.com/sitemap.xml")
    pages = sorted({u for u in re.findall(r"<loc>([^<]+)</loc>", sitemap) if "/en-us/shop/p/" in u and "refurb" not in u})
    for page in pages:
        handle = page.rstrip("/").split("/")[-1]
        name = "Logitech G " + handle.replace("-", " ").upper()
        # Product handles rarely say what the thing is: keep the model lines,
        # drop wheels, lights, cameras, mats and spare parts.
        if not re.match(r"(g\d{3}|pro-|a\d0|astro|f710)", handle) or LOGITECH_NOT_A_DEVICE.search(handle):
            continue
        html = text(page)
        generic = ("mouse", "keyboard", "headset", "gamepad", "wireless", "gaming", "lightspeed", "lightsync", "rgb", "surround", "sound", "mechanical")
        words = [w for w in handle.split("-") if w not in generic and not (len(w) == 1 and w.isdigit())][:3]
        candidates = []
        for part in html.split("content/dam/")[1:]:
            path = "content/dam/" + re.split(r"[\"\\, )]", part, maxsplit=1)[0]
            score = logitech_asset_score(path, words)
            if score > 0:
                url = f"https://resource.logitechg.com/w_640,c_limit,q_auto,f_png/d_transparent.gif/{path}"
                candidates.append((score, path.rsplit("/", 1)[-1], url))
        for colour, url in best_by_colour(candidates):
            yield name, url, page, colour


def sitemap_pages(sitemap: str, keep) -> list[str]:
    urls = re.findall(r"<loc>([^<]+)</loc>", text(sitemap))
    return sorted({u.replace("&amp;", "&").split("?")[0] for u in urls if keep(u)})


def steelseries():
    for page in sitemap_pages("https://steelseries.com/sitemap-products.xml", lambda u: re.search(r"steelseries\.com/gaming-(mice|keyboards|headsets|in-ear-headsets|controllers)/", u)):
        handle = page.rstrip("/").split("/")[-1]
        name = "SteelSeries " + handle.replace("-", " ").title()
        html = text(page)
        words = [w for w in handle.split("-") if w not in ("wireless", "gaming")]
        neutral = ("pdp", "img", "imgbuy", "buy", "buyimg", "png", "jpg", "primary", "on")
        candidates = []
        for url in set(re.findall(r"https://images\.ctfassets\.net/[^\"'\\?\s)<]+", html)):
            file = url.rsplit("/", 1)[-1].lower().split("__")[0]
            file_words = [w for w in re.split(r"[^a-z0-9]+", file) if w]
            if "buy" not in file or not all(w in file_words for w in words):
                continue
            extra = [w for w in file_words if w not in words and not w.isdigit() and w not in neutral and not COLOUR.fullmatch(w)]
            # Fewest edition words first, then the first shot of a colour.
            number = int(next((w for w in reversed(file_words) if w.isdigit()), "9"))
            candidates.append((-len(extra) * 100 - number, file, url))
        found = best_by_colour(candidates)
        if not found:
            image = og_image(html)
            found = [(None, image)] if image else []
        for colour, url in found:
            yield name, url, page, colour


def corsair():
    keep = lambda u: re.search(r"/us/en/p/(gaming-mouse|gaming-headsets|keyboards|controllers)/", u) and "wireless" in u
    pages = sitemap_pages("https://www.corsair.com/us-sitemap-products-1.xml", keep)
    pages += sitemap_pages("https://www.corsair.com/us-sitemap-products-2.xml", keep)
    for page in pages:
        handle = re.sub(r"-ca-\d+[a-z0-9-]*$", "", page.rstrip("/").split("/")[-1])
        name = "Corsair " + handle.replace("-", " ").upper()
        yield name, og_image(text(page)), page, colour_in(handle)


def turtlebeach():
    for page in sitemap_pages("https://www.turtlebeach.com/sitemap.xml", lambda u: "/products/" in u):
        handle = page.rstrip("/").split("/")[-1]
        if not wanted(handle.replace("-", " "), "wireless" if re.search(r"stealth|wireless|kone-air|burst-ii-air|vulcan-ii-tkl-pro|atom|recon-controller-wireless|rematch", handle) else ""):
            continue
        yield "Turtle Beach " + handle.replace("-", " ").title(), og_image(text(page)), page, colour_in(handle)


def aula():
    """aulastar.com lists its products page by page; most are tri-mode
    without saying so, so only wired-only ones are left out."""
    seen = set()
    for number in range(1, 30):
        listing = "https://www.aulastar.com/products/" + ("" if number == 1 else f"list_1_{number}/")
        html = text(listing)
        items = re.findall(r'<a class="inage-a[^"]*" href="(/[a-z-]+/\d+\.html)">\s*<img\s+src="([^"]+)"[^>]*alt="([^"]+)"', html)
        fresh = [item for item in items if item[0] not in seen]
        if not fresh:
            return
        for path, src, alt in fresh:
            seen.add(path)
            name = alt.strip()
            if not wanted(name, "", "wireless"):
                continue
            yield name, urllib.parse.urljoin("https://www.aulastar.com/", src), "https://www.aulastar.com" + path, None


CATALOGS = {
    "razer": razer,
    "logitech": logitech,
    "steelseries": steelseries,
    "corsair": corsair,
    "turtlebeach": turtlebeach,
    "aula": aula,
    "hyperx": shopify("hyperx.com", "HyperX"),
    "audeze": shopify("www.audeze.com", "Audeze"),
    "keychron": shopify("www.keychron.com", "Keychron"),
    "pulsar": shopify("www.pulsar.gg", "Pulsar"),
    "lamzu": shopify("lamzu.com", "Lamzu"),
    "vxe": shopify("vxe.com", "VXE"),
    "glorious": shopify("www.gloriousgaming.com", "Glorious"),
    "attackshark": shopify("attackshark.com", "Attack Shark"),
    "endgamegear": shopify("endgamegear.com", "Endgame Gear"),
    "ajazz": shopify("ajazzbrand.com", "Ajazz"),
    "mchose": shopify("www.mchose.store", "MCHOSE"),
    "soundcore": shopify("us.soundcore.com", "soundcore"),
    "redragon": shopify("www.redragonshop.com", "Redragon"),
    "fantech": shopify("fantechworld.com", "Fantech"),
    "ninjutso": shopify("ninjutso.com", "Ninjutso"),
    "finalmouse": shopify("finalmouse.com", "Finalmouse"),
    "jlab": shopify("www.jlab.com", "JLab"),
    "skullcandy": shopify("www.skullcandy.com", "Skullcandy"),
    "epomaker": shopify("www.epomaker.com", "Epomaker"),
    "scyrox": shopify("www.scyrox.com", "Scyrox"),
    "atk": shopify("atk.store", "ATK"),
    "shokz": shopify("www.shokz.com", "Shokz"),
    "lofree": shopify("www.lofree.co", "Lofree"),
    "ducky": shopify("www.ducky.global", "Ducky"),
    "soundpeats": shopify("www.soundpeats.com", "SoundPEATS"),
}


def product_key(brand: str, name: str) -> str:
    key = family(name)
    parts = key.split("-")
    for i in range(1, min(4, len(parts))):
        if "".join(parts[:i]) == brand:
            return "-".join(parts[i:])
    return key


def build(brand: str) -> list[dict]:
    # Group the catalogue's items into products, each with its colours.
    products: dict[str, dict] = {}
    for name, image, page, colour in CATALOGS[brand]():
        key = product_key(brand, name)
        # A page without its own picture shares the brand logo instead.
        sources = [image] if isinstance(image, str) else list(image or [])
        sources = [s for s in sources if s and "logo" not in s.lower()]
        if not sources or not key:
            continue
        product = products.setdefault(key, {"name": name, "page": page, "pictures": [], "gallery": []})
        if colour == GALLERY:
            product["gallery"] = sources
            continue
        if len(product["pictures"]) >= MAX_COLOURS:
            continue
        label = colour.strip().title() if colour else None
        # "Black-Comes With A Charging Dock" is just Black.
        if label and len(label) > 16 and colour_in(label):
            label = colour_in(label)
        if any((label or "").lower() == (c or "").lower() for c, _ in product["pictures"]):
            continue
        product["pictures"].append((label, sources))

    # Two store pages of one product (an edition and the plain one): when it
    # has named colours, its unnamed picture would only be a duplicate.
    for product in products.values():
        if any(label for label, _ in product["pictures"]):
            product["pictures"] = [(label, sources) for label, sources in product["pictures"] if label]

    def fetch(key: str):
        product = products[key]
        keep_all = bool(re.search(r"earbud|\bbuds\b|in-ear|\btws\b", product["name"], re.I))
        name = product["name"]
        if re.search(r"\bmouse\b|\bmice\b", name, re.I):
            kind = "mouse"
        elif re.search(r"keyboard", name, re.I):
            kind = "keyboard"
        elif re.search(r"headset|headphone", name, re.I):
            kind = "headset"
        elif re.search(r"speaker", name, re.I):
            kind = "speaker"
        else:
            kind = ""
        shots: dict[str, Shot | None] = {}

        def shot(url: str) -> Shot | None:
            if url not in shots:
                address = sized(url)
                body = http(address)
                if not body:
                    address, body = url, http(url)
                found = process(body, keep_all, kind) if body else None
                if found:
                    found.url = "https:" + address if address.startswith("//") else address
                shots[url] = found
            return shots[url]

        labels = [label for label, _ in product["pictures"]]
        targets = {label: colour_rgb(label) for label in labels if label}

        def shows(found: Shot, label: str) -> bool:
            """Whether a gallery shot is of this colour: its own colour is
            nearer this one's than any other of the product's colours."""
            if not found.rgb or not targets.get(label):
                return False
            distance = lambda rgb: sum((a - b) ** 2 for a, b in zip(found.rgb, rgb)) ** 0.5
            nearest = min((l for l in targets if targets[l]), key=lambda l: distance(targets[l]))
            return nearest == label and distance(targets[label]) < 90

        chosen = []
        for label, sources in product["pictures"]:
            # Shots tied to this colour first, in the store's order; the
            # first ideal one ends the search. A clean shot the store ties to
            # the colour beats a gallery shot that only looks the colour.
            candidates = []
            for order, url in enumerate(sources):
                found = shot(url)
                if found:
                    candidates.append(((*found.quality[:3], 1, found.quality[3], -order), found))
                    if good_enough(found.quality):
                        break
            if label and len(labels) > 1 and not any(good_enough(f.quality) for _, f in candidates):
                for url in product["gallery"]:
                    found = shot(url)
                    if found and shows(found, label):
                        candidates.append(((*found.quality[:3], 0, found.quality[3], 0), found))
            if candidates:
                chosen.append((label, max(candidates, key=lambda c: c[0])[1]))

        # Only studio shots of the product: a colour (or a whole product)
        # the store shows only in an advert, a screenshot or on its box is
        # left to the card's own artwork rather than shown that way.
        chosen = [(label, found) for label, found in chosen if found.quality[0] and found.url.startswith("https://")]
        return key, [(label, found.url, found.data) for label, found in chosen]

    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(fetch, list(products)))

    # One picture behind many products is a site placeholder, not a product.
    owners: dict[bytes, set] = {}
    for key, written in results:
        for _, _, data in written:
            owners.setdefault(data, set()).add(key)
    placeholder = {data for data, keys in owners.items() if len(keys) >= 5}

    entries = []
    for key, written in results:
        found = [(label, url) for label, url, data in written if data not in placeholder]
        if not found:
            continue
        product = products[key]
        default = next((u for c, u in found if c and "black" in c.lower()), found[0][1])
        entry = {"brand": brand, "name": product["name"], "image": default, "source": product["page"]}
        named = [{"name": c, "image": u} for c, u in found if c]
        if len(named) >= 2:
            entry["colors"] = named
        entries.append(entry)
    colours = sum(len(e.get("colors", [])) for e in entries)
    print(f"{brand:12} {len(entries):4} products, {colours:4} colour pictures", flush=True)
    return entries


# The user's own cut-outs (scripts/reference) stand in for the store's
# pictures of those models: (brand, words in the product name, colour or
# None for the default picture, reference file).
OVERRIDES = [
    ("ajazz", ["aj159", "apex"], "Blue", "mouse-ajazz-aj159-apex-blue.png"),
    ("logitech", ["pro", "x2", "superstrike"], None, "mouse-logitech-pro-x2-superstrike.png"),
    ("razer", ["blackshark", "v2", "hyperspeed"], "Black", "headset-razer-blackshark-v2-hyperspeed-black.png"),
    ("soundcore", ["select", "4", "go"], "Midnight Black", "speaker-soundcore-select-4-go-black.png"),
    ("aula", ["f75", "gasket"], None, "keyboard-aula-f75.png"),
    # The pictures the user's own app shows today: each product's default.
    ("ajazz", ["aj159", "apex"], None, "cards/ajazzaj159apex.png"),
    ("aula", ["f75"], None, "cards/aulaf75.png", "AULA F75"),
    ("logitech", ["pro", "x2", "superstrike"], None, "cards/logitechprox2superstrike.png"),
    ("razer", ["blackshark", "v2", "hyperspeed"], None, "cards/razerblacksharkv2hyperspeed.png"),
    ("soundcore", ["select", "4", "go"], None, "cards/soundcoreselect4go.png"),
]


def apply_references(brand: str, entries: list[dict]) -> None:
    for owner, words, colour, file, *keep in OVERRIDES:
        if owner != brand or not (REFERENCE_DIR / file).exists():
            continue
        matching = [e for e in entries if all(w in re.split(r"[^a-z0-9]+", e["name"].lower()) for w in words)]
        if not matching and keep:
            # The user owns it, but the store no longer sells it.
            matching = [{"brand": brand, "name": keep[0], "source": ""}]
            entries.append(matching[0])
        if not matching:
            continue
        entry = min(matching, key=lambda e: len(e["name"]))
        holder = entry
        if colour:
            holder = next((c for c in entry.get("colors", []) if c["name"].lower() == colour.lower()), entry)
        picture = _crop(Image.open(REFERENCE_DIR / file).convert("RGBA"))
        if picture is None:
            continue
        picture.thumbnail((MAX_SIDE, MAX_SIDE), Image.LANCZOS)
        target = f"products/{brand}/{product_key(brand, entry['name'])}" + (f"--{slug(colour)}" if colour else "") + ".webp"
        (ROOT / "public" / target).parent.mkdir(parents=True, exist_ok=True)
        (ROOT / "public" / target).write_bytes(_encode(picture))
        holder["file"] = "/" + target
        print(f"{brand:12} reference picture for {entry['name'][:40]} ({colour or 'default'})", flush=True)


def picture_of(item: dict) -> str:
    """What a product or colour shows: its bundled file, else its address."""
    return item.get("file") or item.get("image") or ""


def dedupe(index: list[dict]) -> int:
    """A colour showing the same picture as another colour of that product
    shows nothing new and is dropped. Bundled files no entry names are
    removed. Returns the number of files removed."""
    for entry in index:
        seen: set[str] = set()
        colours = []
        for colour in entry.get("colors", []):
            if picture_of(colour) and picture_of(colour) not in seen:
                seen.add(picture_of(colour))
                colours.append(colour)
        if len(colours) >= 2:
            entry["colors"] = colours
        else:
            entry.pop("colors", None)
            # A single colour left: it is the product's picture.
            if colours:
                for field in ("file", "image"):
                    entry.pop(field, None)
                    if colours[0].get(field):
                        entry[field] = colours[0][field]
    kept = {e.get("file") for e in index} | {c.get("file") for e in index for c in e.get("colors", [])}
    removed = 0
    for path in OUT_DIR.rglob("*.webp") if OUT_DIR.exists() else []:
        if "/" + path.relative_to(ROOT / "public").as_posix() not in kept:
            path.unlink()
            removed += 1
    return removed


def save(index: list[dict]) -> None:
    index.sort(key=lambda e: (e["brand"], e["name"].lower()))
    INDEX.write_text(json.dumps(index, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


def main():
    index = json.loads(INDEX.read_text(encoding="utf-8")) if INDEX.exists() else []
    if sys.argv[1:] == ["--dedupe"]:
        index = [e for e in index if not TEST_PRODUCT.search(e["name"])]
        removed = dedupe(index)
        save(index)
        print(f"{len(index)} products, {removed} duplicate or unused pictures removed")
        return
    brands = sys.argv[1:] or list(CATALOGS)
    for brand in brands:
        # PNG too: databases built before 0.3.34 wrote PNG.
        for old in [*(OUT_DIR / brand).glob("*.png"), *(OUT_DIR / brand).glob("*.webp")] if (OUT_DIR / brand).exists() else []:
            old.unlink()
        entries = build(brand)
        apply_references(brand, entries)
        index = [e for e in index if e["brand"] != brand] + entries
        # Saved after every brand: a long run that is cut short keeps what
        # it finished.
        save(index)
    removed = dedupe(index)
    save(index)
    if removed:
        print(f"{removed} unused bundled pictures removed")
    pictures = {picture_of(e) for e in index} | {picture_of(c) for e in index for c in e.get("colors", [])}
    bundled = {p for p in pictures if p.startswith("/products/")}
    print(f"{len(index)} products, {len(pictures)} pictures ({len(bundled)} bundled)")


if __name__ == "__main__":
    main()

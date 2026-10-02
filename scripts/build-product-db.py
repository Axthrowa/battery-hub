# Copyright (c) 2026 AxthrowA. All rights reserved.
"""Build the bundled product picture database.

For every brand Battery Hub reads, list that brand's current wireless mice,
keyboards, headsets, earbuds, speakers and controllers from its own store,
take each product's pictures (one per colour) from the brand's own site,
cut a plain light background away, convert to PNG and write:

    public/products/<brand>/<product>[--<colour>].png
    public/product-images.json
        [{brand, name, file, source, colors: [{name, file}]}]

`file` is the default picture (black where there is one); `colors` lists
every colour the store shows, when there are two or more.

Run from the repository root:  python scripts/build-product-db.py [brand ...]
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
from PIL import Image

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
COLOUR_WORDS = (
    r"black|white|pink|blue|red|green|grey|gray|silver|carbon|purple|yellow|orange|mint|lilac|lavender|frost|cream|beige|"
    r"navy|gold|cyan|teal|brown|ivory|sakura|graphite|steel|slate|charcoal|midnight|arctic|mercury|quartz|camo|clear|"
    r"transparent|translucent|aqua|coral|peach|rose|olive|sand|khaki|magenta|violet"
)
COLOUR = re.compile(rf"\b({COLOUR_WORDS})\b", re.I)


def http(url: str, data: bytes | None = None, headers: dict | None = None, timeout: int = 30) -> bytes | None:
    request = urllib.request.Request(url, data=data, headers={"User-Agent": UA, **(headers or {})})
    for attempt in range(3):
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return response.read()
        except urllib.error.HTTPError as err:
            if err.code == 429 and attempt < 2:
                time.sleep(5 * (attempt + 1))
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

    Only when the border is one light colour; the background is flooded in
    from the edges, so light parts inside the product stay."""
    a = np.asarray(picture.convert("RGBA")).copy()
    h, w = a.shape[:2]
    border = np.concatenate([a[0], a[-1], a[:, 0], a[:, -1]])
    if (border[:, 3] < 16).mean() > 0.5:
        return picture  # already cut out
    bg = np.median(border[:, :3], axis=0)
    if bg.min() < 200:
        return picture  # a scene, not a studio shot
    dist = np.abs(a[:, :, :3].astype(int) - bg).max(axis=2)
    tolerance = 22
    near = dist <= tolerance
    edge = np.zeros_like(near)
    edge[0, :] = edge[-1, :] = True
    edge[:, 0] = edge[:, -1] = True
    if near[edge].mean() < 0.85:
        return picture
    mask = near & edge
    while True:
        grown = _dilate(mask) & near
        if (grown == mask).all():
            break
        mask = grown
    alpha = a[:, :, 3].astype(int)
    alpha[mask] = 0
    ring = _dilate(mask) & ~mask
    soft = np.clip((dist - tolerance) * 255 // tolerance, 0, 255)
    alpha[ring] = np.minimum(alpha[ring], soft[ring])
    a[:, :, 3] = alpha.astype(np.uint8)
    out = Image.fromarray(a, "RGBA")
    box = out.getchannel("A").point(lambda v: 255 if v > 8 else 0).getbbox()
    if box:
        pad = 4
        out = out.crop((max(0, box[0] - pad), max(0, box[1] - pad), min(w, box[2] + pad), min(h, box[3] + pad)))
    return out


def png(image_bytes: bytes) -> bytes | None:
    try:
        picture = Image.open(io.BytesIO(image_bytes))
        picture.load()
    except Exception:
        return None
    picture = picture.convert("RGBA")
    picture.thumbnail((MAX_SIDE * 2, MAX_SIDE * 2), Image.LANCZOS)
    picture = cut_background(picture)
    picture.thumbnail((MAX_SIDE, MAX_SIDE), Image.LANCZOS)
    out = io.BytesIO()
    picture.save(out, "PNG", optimize=True)
    if out.tell() > MAX_BYTES:
        out = io.BytesIO()
        picture.quantize(256, method=Image.Quantize.FASTOCTREE).save(out, "PNG", optimize=True)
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
                    yield name, images[0]["src"], page_url, None
                for colour, src in colours:
                    yield name, src, page_url, colour

    return run


def shopify_colours(product: dict) -> list[tuple[str, str]]:
    """(colour, picture) for each value of the product's colour option."""
    options = product.get("options") or []
    position = next(
        (o.get("position") for o in options if re.search(r"colou?r|colorway|style|edition", o.get("name", ""), re.I)), None
    )
    if not position:
        return []
    by_variant = {}
    for image in product.get("images") or []:
        for variant_id in image.get("variant_ids") or []:
            by_variant[variant_id] = image["src"]
    out, seen = [], set()
    for variant in product.get("variants") or []:
        colour = (variant.get(f"option{position}") or "").strip()
        if not colour or colour.lower() in seen or len(colour) > 40:
            continue
        src = (variant.get("featured_image") or {}).get("src") or by_variant.get(variant.get("id"))
        if not src:
            continue
        seen.add(colour.lower())
        out.append((colour, src))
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
        if not image or "logo" in image.lower() or not key:
            continue
        product = products.setdefault(key, {"name": name, "page": page, "pictures": []})
        if len(product["pictures"]) >= MAX_COLOURS:
            continue
        label = colour.strip().title() if colour else None
        # "Black-Comes With A Charging Dock" is just Black.
        if label and len(label) > 16 and colour_in(label):
            label = colour_in(label)
        if any((label or "").lower() == (c or "").lower() for c, _ in product["pictures"]):
            continue
        product["pictures"].append((label, image))

    jobs = []
    for key, product in products.items():
        for colour, image in product["pictures"]:
            file = f"products/{brand}/{key}" + (f"--{slug(colour)}" if colour else "") + ".png"
            jobs.append((key, colour, image, file))

    def fetch(job):
        key, colour, image, file = job
        body = http(sized(image)) or http(image)
        data = png(body) if body else None
        if not data:
            return job, None
        target = ROOT / "public" / file
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        return job, data

    with ThreadPoolExecutor(6) as pool:
        results = list(pool.map(fetch, jobs))

    # One picture behind many products is a site placeholder, not a product.
    owners: dict[bytes, set] = {}
    for (key, *_), data in results:
        if data:
            owners.setdefault(data, set()).add(key)
    placeholder = {data for data, keys in owners.items() if len(keys) >= 5}

    pictures: dict[str, list] = {}
    for (key, colour, _, file), data in results:
        if not data:
            continue
        if data in placeholder:
            (ROOT / "public" / file).unlink(missing_ok=True)
            continue
        pictures.setdefault(key, []).append((colour, "/" + file))

    entries = []
    for key, found in pictures.items():
        product = products[key]
        default = next((f for c, f in found if c and "black" in c.lower()), found[0][1])
        entry = {"brand": brand, "name": product["name"], "file": default, "source": product["page"]}
        named = [{"name": c, "file": f} for c, f in found if c]
        if len(named) >= 2:
            entry["colors"] = named
        entries.append(entry)
    colours = sum(len(e.get("colors", [])) for e in entries)
    print(f"{brand:12} {len(entries):4} products, {colours:4} colour pictures", flush=True)
    return entries


def main():
    brands = sys.argv[1:] or list(CATALOGS)
    index = json.loads(INDEX.read_text(encoding="utf-8")) if INDEX.exists() else []
    for brand in brands:
        for old in (OUT_DIR / brand).glob("*.png") if (OUT_DIR / brand).exists() else []:
            old.unlink()
        index = [e for e in index if e["brand"] != brand] + build(brand)
    index.sort(key=lambda e: (e["brand"], e["name"].lower()))
    INDEX.write_text(json.dumps(index, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    files = {e["file"] for e in index} | {c["file"] for e in index for c in e.get("colors", [])}
    total = sum((ROOT / "public" / f.lstrip("/")).stat().st_size for f in files)
    print(f"{len(index)} products, {len(files)} pictures, {total / 1_000_000:.1f} MB")


if __name__ == "__main__":
    main()

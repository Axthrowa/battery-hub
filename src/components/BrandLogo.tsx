import type { DeviceBrand, DeviceKind } from "../lib/bridge";

// A device with no artwork and a brand we have no logo for used to fall back
// to one shared placeholder, so a keyboard, a mouse and a headset all looked
// alike. Drawing what the thing actually is costs nothing and reads instantly.
const KIND_PATHS: Partial<Record<DeviceKind, string>> = {
  keyboard:
    "M3 6.5h18a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1Zm2.5 3v1.5H7V9.5H5.5Zm3 0v1.5H10V9.5H8.5Zm3 0v1.5H13V9.5h-1.5Zm3 0v1.5H16V9.5h-1.5Zm3 0v1.5H19V9.5h-1.5Zm-12 3v1.5H7v-1.5H5.5Zm3 0v1.5H16v-1.5H8.5Zm9 0v1.5H19v-1.5h-1.5Z",
  mouse:
    "M12 2a6 6 0 0 0-6 6v8a6 6 0 0 0 12 0V8a6 6 0 0 0-6-6Zm-.75 4.5h1.5v3.75h-1.5V6.5Z",
  headset:
    "M12 3a8 8 0 0 0-8 8v5.5A2.5 2.5 0 0 0 6.5 19H8a1 1 0 0 0 1-1v-4a1 1 0 0 0-1-1H6v-2a6 6 0 0 1 12 0v2h-2a1 1 0 0 0-1 1v4a1 1 0 0 0 1 1h1.5A2.5 2.5 0 0 0 20 16.5V11a8 8 0 0 0-8-8Z",
  speaker:
    "M5 6a3 3 0 0 1 3-3h8a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3V6Zm7 1a2 2 0 1 0 0 4 2 2 0 0 0 0-4Zm0 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z",
  gamepad:
    "M7 6h10a5 5 0 0 1 4.9 6.02l-1.5 6A3 3 0 0 1 17.48 20a3.02 3.02 0 0 1-2.91-2.27L13.8 15h-3.6l-.77 2.73A3.02 3.02 0 0 1 6.52 20a3 3 0 0 1-2.92-1.98l-1.5-6A5 5 0 0 1 7 6Zm1 4v1.5H6.5V13H8v1.5h1.5V13H11v-1.5H9.5V10H8Zm8 0a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm2 2a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm-4 0a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm2 2a1 1 0 1 0 0 2 1 1 0 0 0 0-2Z",
};

interface BrandLogoProps {
  brand: DeviceBrand;
  kind?: DeviceKind;
  size?: number;
  className?: string;
  /** Custom artwork the user picked for this device. */
  logo?: string;
  /** Bundled brand mark selected by the device catalog. */
  catalogLogo?: string | null;
  onPick?: () => void;
  onClear?: () => void;
  pickLabel?: string;
  clearLabel?: string;
}

// Artwork for a brand arrives with the app so a device that is recognised is
// also dressed correctly the moment it is added — nothing to pick by hand.
// Marks that are near-black in their brand colour are lifted to a light
// neutral; on this panel the originals would be invisible.
const KNOWN: Record<string, { color: string; src: string }> = {
  razer: { color: "#44d62c", src: "/brands/razer.svg" },
  logitech: { color: "#00b8fc", src: "/brands/logitech.svg" },
  ajazz: { color: "#d81e06", src: "/brands/ajazz.png" },
  aula: { color: "#38bdf8", src: "/brands/generic.svg" },
  soundcore: { color: "#00c2a8", src: "/brands/soundcore.svg" },
  anker: { color: "#00c2a8", src: "/brands/soundcore.svg" },
  steelseries: { color: "#ff5200", src: "/brands/steelseries.svg" },
  corsair: { color: "#e6e9ef", src: "/brands/corsair.svg" },
  hyperx: { color: "#e21836", src: "/brands/hyperx.svg" },
  asus: { color: "#e6e9ef", src: "/brands/asus.svg" },
  sony: { color: "#ffffff", src: "/brands/sony.svg" },
  playstation: { color: "#003791", src: "/brands/sony.svg" },
  xbox: { color: "#107c10", src: "/brands/generic.svg" },
  microsoft: { color: "#00a4ef", src: "/brands/generic.svg" },
  nintendo: { color: "#e60012", src: "/brands/generic.svg" },
  "8bitdo": { color: "#d32f2f", src: "/brands/generic.svg" },
  gamesir: { color: "#ff3d00", src: "/brands/generic.svg" },
  flydigi: { color: "#00e5ff", src: "/brands/generic.svg" },
  samsung: { color: "#e6e9ef", src: "/brands/samsung.svg" },
  apple: { color: "#e6e9ef", src: "/brands/apple.svg" },
  xiaomi: { color: "#ff6900", src: "/brands/xiaomi.svg" },
  huawei: { color: "#e6e9ef", src: "/brands/huawei.svg" },
  jbl: { color: "#ff3300", src: "/brands/jbl.svg" },
  bose: { color: "#e6e9ef", src: "/brands/bose.svg" },
  hp: { color: "#0096d6", src: "/brands/hp.svg" },
  dell: { color: "#007db8", src: "/brands/dell.svg" },
  lenovo: { color: "#e2231a", src: "/brands/lenovo.svg" },
  redragon: { color: "#e6e9ef", src: "/brands/redragon.svg" },
  beats: { color: "#005571", src: "/brands/beats.svg" },
  sennheiser: { color: "#e6e9ef", src: "/brands/sennheiser.svg" },
  keychron: { color: "#38bdf8", src: "/brands/generic.svg" },
  glorious: { color: "#eab308", src: "/brands/generic.svg" },
  pulsar: { color: "#3b82f6", src: "/brands/generic.svg" },
  varmilo: { color: "#ec4899", src: "/brands/generic.svg" },
  bytech: { color: "#06b6d4", src: "/brands/generic.svg" },
  attackshark: { color: "#ef4444", src: "/brands/generic.svg" },
  vgn: { color: "#a855f7", src: "/brands/generic.svg" },
  vxe: { color: "#a855f7", src: "/brands/generic.svg" },
  lamzu: { color: "#06b6d4", src: "/brands/generic.svg" },
  darmoshark: { color: "#f97316", src: "/brands/generic.svg" },
  machenike: { color: "#6366f1", src: "/brands/generic.svg" },
  fantech: { color: "#dc2626", src: "/brands/generic.svg" },
  nuphy: { color: "#10b981", src: "/brands/generic.svg" },
  epomaker: { color: "#f43f5e", src: "/brands/generic.svg" },
  royalkludge: { color: "#e11d48", src: "/brands/generic.svg" },
  akko: { color: "#ec4899", src: "/brands/generic.svg" },
  monsgeek: { color: "#8b5cf6", src: "/brands/generic.svg" },
  wooting: { color: "#f59e0b", src: "/brands/generic.svg" },
  ducky: { color: "#3b82f6", src: "/brands/generic.svg" },
  endgamegear: { color: "#0284c7", src: "/brands/generic.svg" },
  finalmouse: { color: "#e2e8f0", src: "/brands/generic.svg" },
  roccat: { color: "#00c0f3", src: "/brands/generic.svg" },
  turtlebeach: { color: "#0284c7", src: "/brands/generic.svg" },
};

const FALLBACK = { color: "#8b9bb4", src: "/brands/generic.svg" };

function resolve(brand: string) {
  return KNOWN[brand.toLowerCase()] ?? FALLBACK;
}

export function brandAccent(brand: DeviceBrand) {
  return resolve(brand).color;
}

export function BrandLogo({
  brand,
  kind,
  size = 22,
  className = "",
  logo,
  catalogLogo,
  onPick,
  onClear,
  pickLabel,
  clearLabel,
}: BrandLogoProps) {
  const { color, src } = resolve(brand);
  const known = !!catalogLogo || src !== FALLBACK.src;
  const shape = kind ? KIND_PATHS[kind] : undefined;
  const image =
    !logo && !known && shape ? (
      <svg
        viewBox="0 0 24 24"
        width={size}
        height={size}
        fill={color}
        style={{ display: "block" }}
        aria-hidden
      >
        <path d={shape} />
      </svg>
    ) : (
      <img
        src={logo ?? catalogLogo ?? src}
        alt=""
        width={size}
        height={size}
        draggable={false}
        style={{ display: "block", objectFit: "contain" }}
      />
    );
  const shell = `inline-grid place-items-center rounded-xl border border-white/10 bg-black/35 p-2 ${className}`;

  if (!onPick) {
    return (
      <span className={shell} style={{ boxShadow: `0 0 18px ${color}22` }} aria-hidden>
        {image}
      </span>
    );
  }

  return (
    <span className="group relative shrink-0">
      <button
        type="button"
        onClick={onPick}
        title={pickLabel}
        aria-label={pickLabel}
        className={`${shell} cursor-pointer transition hover:border-accent/50`}
        style={{ boxShadow: `0 0 18px ${color}22` }}
      >
        {image}
      </button>
      {logo && onClear ? (
        <button
          type="button"
          onClick={onClear}
          title={clearLabel}
          aria-label={clearLabel}
          className="absolute -top-1 -right-1 hidden h-4 w-4 place-items-center rounded-full border border-white/15 bg-ink-900 text-[9px] leading-none text-neutral-400 transition group-hover:grid hover:text-red-300"
        >
          ✕
        </button>
      ) : null}
    </span>
  );
}

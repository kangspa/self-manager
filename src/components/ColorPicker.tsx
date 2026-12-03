import { useEffect, useRef, useState, type PointerEvent as RPointerEvent } from "react";

/*
 * The free colour picker: a colour wheel (angle = hue, distance from the
 * centre = saturation), 채도 (saturation) and 명도 (brightness) sliders, and
 * HEX and R/G/B boxes. Internally the colour is HSV (hue, saturation,
 * value/brightness), which maps directly onto the wheel and sliders; the
 * outside world only sees "#rrggbb" strings.
 * Used by: components/ColorField (its "다른 색" dialog).
 */

// ---- colour maths ----
// h in degrees 0-360, s and v in 0-1.
type Hsv = { h: number; s: number; v: number };
type Rgb = [number, number, number];

// Standard HSV -> RGB formula, written compactly; 0-255 each.
function hsvToRgb({ h, s, v }: Hsv): Rgb {
  const f = (n: number) => {
    const k = (n + h / 60) % 6;
    return Math.round((v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255);
  };
  return [f(5), f(3), f(1)];
}

function rgbToHsv([r, g, b]: Rgb): Hsv {
  [r, g, b] = [r / 255, g / 255, b / 255];
  const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
  let h = 0;
  if (d) h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return { h: (h * 60 + 360) % 360, s: max ? d / max : 0, v: max };
}

const rgbToHex = (c: Rgb) => `#${c.map((x) => x.toString(16).padStart(2, "0")).join("")}`;
const hsvToHex = (c: Hsv) => rgbToHex(hsvToRgb(c));

// "#rgb" / "#rrggbb" (the # optional) -> RGB; null when not a hex colour.
function hexToRgb(hex: string): Rgb | null {
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return null;
  const full = m[1].length === 3 ? m[1].split("").map((c) => c + c).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16)) as Rgb;
}

/** Typed text -> canonical "#rrggbb" (lower case, 6 digits), or null if it is not a colour. */
export const normalizeHex = (s: string) => {
  const rgb = hexToRgb(s);
  return rgb ? rgbToHex(rgb) : null;
};

const clamp = (x: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, x));

/**
 * The picker itself. `value` = "#rrggbb"; every change (dragging included)
 * calls `onChange` with the new colour, so the caller decides when to save.
 */
export function ColorPicker({ value, onChange }: { value: string; onChange: (hex: string) => void }) {
  // HSV is kept apart from `value`: grey has no hue, so converting back from
  // hex would make the wheel's knob jump to red while dragging brightness.
  const [hsv, setHsv] = useState<Hsv>(() => rgbToHsv(hexToRgb(value) ?? [75, 139, 245]));
  const [hexText, setHexText] = useState(value);
  const wheel = useRef<HTMLDivElement>(null);
  const rgb = hsvToRgb(hsv);

  // Follow a change made outside (e.g. a palette dot) unless it is the colour already shown.
  useEffect(() => {
    if (normalizeHex(value) && normalizeHex(value) !== hsvToHex(hsv)) {
      setHsv(rgbToHsv(hexToRgb(value)!));
      setHexText(value);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);

  const commit = (n: Hsv, text?: string) => {
    setHsv(n);
    const hex = hsvToHex(n);
    setHexText(text ?? hex);
    onChange(hex);
  };

  // The wheel: pointer capture keeps the moves coming while the finger/mouse
  // is down, even outside the circle.
  const onWheel = (e: RPointerEvent<HTMLDivElement>) => {
    const el = wheel.current;
    if (!el) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    let cur = hsv;
    const at = (ev: PointerEvent | RPointerEvent) => {
      const r = el.getBoundingClientRect();
      const dx = ev.clientX - (r.left + r.width / 2), dy = ev.clientY - (r.top + r.height / 2);
      // 0° at the top, clockwise: the same as the conic gradient.
      const h = ((Math.atan2(dx, -dy) * 180) / Math.PI + 360) % 360;
      cur = { ...cur, h, s: Math.min(1, Math.hypot(dx, dy) / (r.width / 2)) };
      commit(cur);
    };
    at(e);
    const up = () => {
      el.removeEventListener("pointermove", at);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
    };
    el.addEventListener("pointermove", at);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };

  const knob = (hsv.h * Math.PI) / 180;
  const setRgb = (i: number, x: string) => {
    const n = [...rgb] as Rgb;
    n[i] = clamp(Math.round(Number(x) || 0), 0, 255);
    // Keep the hue when the typed colour is grey (it has none).
    const next = rgbToHsv(n);
    commit(next.s === 0 ? { ...next, h: hsv.h } : next);
  };
  return (
    <div className="cpick">
      <div className="cpick-main">
        <div ref={wheel} className="cpick-wheel" onPointerDown={onWheel} style={{ ["--dim" as any]: 1 - hsv.v }} aria-label="색상 휠">
          <span className="cpick-knob" style={{ left: `${50 + Math.sin(knob) * hsv.s * 50}%`, top: `${50 - Math.cos(knob) * hsv.s * 50}%`, background: hsvToHex(hsv) }} />
        </div>
        <div className="cpick-side">
          <span className="cpick-preview" style={{ background: hsvToHex(hsv) }} />
          <label className="cpick-slider">
            <span>채도 <b>{Math.round(hsv.s * 100)}</b></span>
            <input type="range" min={0} max={100} value={Math.round(hsv.s * 100)} onChange={(e) => commit({ ...hsv, s: Number(e.target.value) / 100 })} style={{ background: `linear-gradient(to right, ${hsvToHex({ ...hsv, s: 0 })}, ${hsvToHex({ ...hsv, s: 1 })})` }} />
          </label>
          <label className="cpick-slider">
            <span>명도 <b>{Math.round(hsv.v * 100)}</b></span>
            <input type="range" min={0} max={100} value={Math.round(hsv.v * 100)} onChange={(e) => commit({ ...hsv, v: Number(e.target.value) / 100 })} style={{ background: `linear-gradient(to right, #000, ${hsvToHex({ ...hsv, v: 1 })})` }} />
          </label>
        </div>
      </div>
      <div className="cpick-codes">
        <label>
          <span>HEX</span>
          <input
            value={hexText}
            spellCheck={false}
            placeholder="#4b8bf5"
            onChange={(e) => {
              setHexText(e.target.value);
              const rgbIn = hexToRgb(e.target.value);
              if (rgbIn) {
                const next = rgbToHsv(rgbIn);
                commit(next.s === 0 ? { ...next, h: hsv.h } : next, e.target.value);
              }
            }}
            onBlur={() => setHexText(hsvToHex(hsv))}
          />
        </label>
        {(["R", "G", "B"] as const).map((k, i) => (
          <label key={k}>
            <span>{k}</span>
            <input type="number" min={0} max={255} value={rgb[i]} onChange={(e) => setRgb(i, e.target.value)} />
          </label>
        ))}
      </div>
    </div>
  );
}

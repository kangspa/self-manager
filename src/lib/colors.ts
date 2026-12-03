import { usePrefJson } from "./uiPrefs";

/*
 * The colour palette: the fixed colours offered first wherever a colour is
 * picked (components/ColorField), before "다른 색" opens the full picker.
 * The user can change it (설정 › 일반 › 색 팔레트); it is a synced preference,
 * so every device of the profile offers the same colours.
 * Used by: components/ColorField, features/settings (GeneralSection,
 * OptionsSection, TemplateSections: a new value's colour).
 */

/** The palette until the user changes it. */
export const DEFAULT_PALETTE = ["#9b9b9b", "#f56c6c", "#f5a623", "#f2d024", "#3bb273", "#2bb3c0", "#4b8bf5", "#b06cf5", "#e86fb0"];
/** More dots than this no longer fit one row on the phone. */
export const PALETTE_MAX = 16;

/** True for a "#rrggbb" colour (the only form stored). */
export const isHex = (s: unknown): s is string => typeof s === "string" && /^#[0-9a-f]{6}$/i.test(s);

// Whatever is stored (another version's data included) -> a usable palette.
const readPalette = (v: unknown): string[] => {
  const list = Array.isArray(v) ? [...new Set(v.filter(isHex).map((c) => c.toLowerCase()))].slice(0, PALETTE_MAX) : [];
  return list.length ? list : DEFAULT_PALETTE;
};

/** [palette, save]. Saving the default (or an empty list) stores it as is; reading falls back to the default. */
export function usePalette() {
  return usePrefJson<string[]>("palette", readPalette);
}

/** The colour for the `n`-th new value of a list: walks through the palette, skipping its first (grey) entry. */
export const nthColor = (palette: string[], n: number) => (palette.length > 1 ? palette[1 + (n % (palette.length - 1))] : palette[0]);

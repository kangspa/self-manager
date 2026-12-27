import { isAndroid } from "../lib/platform";
import { useState } from "react";

/*
 * Emoji choice for daily-management items (일일 관리), and the small icon
 * that shows the chosen emoji/colour wherever such an item appears.
 */

// [tab name, space-separated emoji] per tab of the picker.
const GROUPS: [string, string][] = [
  ["생활", "☀️ 🌙 🛏️ 🚿 🪥 🧴 💊 💉 🩺 🧘 🛁 🧺 🧹 🍽️ 🍳 🥗 🥛 💧 ☕ 🍵 🍎 🥦 🍚 🚭 🍺"],
  ["운동", "🏃 🚶 🚴 🏊 🏋️ 🤸 🧗 ⚽ 🏀 🎾 🏸 ⛳ 🥊 🧘‍♀️ 🦵 💪 🫀 🏔️ 🚵 🛹"],
  ["공부·일", "📚 📖 ✍️ 📝 💻 ⌨️ 🧠 🎓 🗂️ 📊 📈 🧾 💼 🗓️ ⏰ ⏳ 🔔 📌 ✅ 🎯"],
  ["취미", "🎨 🎹 🎸 🎧 🎮 📷 🎬 🧩 🧶 🪴 🌱 🌸 🐶 🐱 🍳 ✈️ 🏕️ 🎤 🎻 🎲"],
  ["마음", "😀 😊 🥰 😌 😴 🤒 😤 😢 🙏 💖 ❤️ 💛 💚 💙 💜 ⭐ ✨ 🔥 🌈 🍀"],
  ["돈·집", "💰 💳 🪙 🧮 🏦 🛒 🏠 🔑 🧰 🪛 🚗 🚌 🚇 📦 🎁 📮 ☎️ 📱 🔋 🌐"],
];

/**
 * Grid of common emoji, plus a box to paste any other one.
 * `onChange(e)` gets the picked emoji, or null for "이모지 없음" (none).
 * Used by: features/settings/TemplateSections (daily item editor).
 */
export function EmojiPicker({ value, onChange }: { value: string | null; onChange: (e: string | null) => void }) {
  const [group, setGroup] = useState(0);
  const [typed, setTyped] = useState("");
  return (
    <div className="epick">
      <div className="epick-tabs" role="group" aria-label="이모지 묶음">
        {GROUPS.map(([name], i) => (
          <button key={name} type="button" className={i === group ? "on" : ""} aria-pressed={i === group} onClick={() => setGroup(i)}>{name}</button>
        ))}
      </div>
      <div className="epick-grid">
        {GROUPS[group][1].split(" ").map((e) => (
          <button key={e} type="button" className={value === e ? "on" : ""} aria-pressed={value === e} onClick={() => onChange(e)} aria-label={e}>{e}</button>
        ))}
      </div>
      <div className="row">
        <input
          className="grow"
          style={{ flexBasis: 180 }}
          value={typed}
          aria-label="다른 이모지"
          title={isAndroid ? "키보드의 이모지를 붙여넣으세요" : "Win+. 으로 이모지를 입력하세요"}
          placeholder="다른 이모지 붙여넣기"
          onChange={(e) => {
            setTyped(e.target.value);
            // Keep one emoji (a grapheme, so flags and skin tones stay whole).
            const seg = new Intl.Segmenter(undefined, { granularity: "grapheme" });
            const first = [...seg.segment(e.target.value.trim())][0]?.segment;
            if (first && /\p{Extended_Pictographic}|\p{Regional_Indicator}/u.test(first)) onChange(first);
          }}
        />
        <button type="button" className="btn sm" onClick={() => onChange(null)} disabled={!value}>이모지 없음</button>
      </div>
    </div>
  );
}

/**
 * How a daily item is marked everywhere: its emoji (on a circle of its
 * colour when it has one), or just a coloured dot when there is no emoji. Both
 * take the same room, so names line up and stay put when an emoji is chosen.
 * Used by: features/daily (Daily, DayModal), home widget daily, features/settings/TemplateSections.
 */
export function PresetIcon({ emoji, color, size = 22 }: { emoji?: string | null; color?: string | null; size?: number }) {
  if (!emoji)
    return (
      <span className="preset-emoji" style={{ width: size, height: size }}>
        <span className="dot" style={{ ["--c" as any]: color || "var(--accent)", width: Math.round(size * 0.4), height: Math.round(size * 0.4) }} />
      </span>
    );
  return (
    <span className={`preset-emoji ${color ? "filled" : ""}`} style={{ width: size, height: size, fontSize: Math.round(size * (color ? 0.62 : 0.8)), background: color || undefined }}>
      {emoji}
    </span>
  );
}

import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;
// Chosen by scripts/dev.mjs when 1420 is taken (see `npm run app`).
const port = Number(process.env.SM_DEV_PORT) || 1420;

// BlockNote's emoji menu can load its search words in 24 languages (3 MB in
// every exe and APK). The editor is Korean, and "en" is what it falls back to.
const KEEP = ["ko", "en"];
const emojiLanguages: Plugin = {
  name: "emoji-languages",
  apply: "build",
  transform(code, id) {
    if (!id.split("?")[0].replace(/\\/g, "/").endsWith("/@blocknote/core/dist/emoji-data.js")) return;
    const kept: string[] = [];
    let dropped = 0;
    const out = code.replace(/^\s*"?([a-z]{2}(?:-[a-z]+)?)"?: \(\) => import\("\.\/[^"]+"\),?$/gm, (line, lang: string) => {
      if (KEEP.includes(lang)) return kept.push(lang), line;
      dropped++;
      return "";
    });
    // A BlockNote update can change this file: say so instead of growing back unnoticed.
    if (dropped < 20 || kept.length !== KEEP.length) {
      this.warn(`emoji languages: kept ${kept.join(", ") || "none"}, dropped ${dropped} (BlockNote changed? see vite.config.ts)`);
      return;
    }
    return { code: out, map: null };
  },
};

export default defineConfig({
  plugins: [react(), emojiLanguages],
  clearScreen: false,
  server: {
    port,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: port + 1 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: { target: "es2022", chunkSizeWarningLimit: 1200 },
});

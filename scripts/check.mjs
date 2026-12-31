// `npm run check`: everything a change has to pass (see CLAUDE.md), at once where
// possible: the types and the web build, the formatting, and clippy before the Rust
// tests (cargo lets only one of those two into the target folder at a time).
// One line per check; one that fails shows its errors. The whole outputs are in
// src-tauri/target/check/.
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const rust = path.join(root, "src-tauri");
const logs = path.join(rust, "target", "check");
fs.mkdirSync(logs, { recursive: true });

// rustup's folder is not on the PATH of every terminal. (Windows calls it "Path".)
const env = { ...process.env, FORCE_COLOR: "0", CARGO_TERM_COLOR: "never" };
const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
env[key] = path.join(os.homedir(), ".cargo", "bin") + path.delimiter + (env[key] ?? "");

const LINES = 60;
const seconds = (since) => `${((Date.now() - since) / 1000).toFixed(1)}초`;
const started = Date.now();
let failed = 0;

/** Runs one fixed command. `from`: where the part worth showing of a failure starts. */
function run(name, cwd, command, from) {
  const at = Date.now();
  return new Promise((resolve) => {
    const child = spawn(command, { cwd, env, shell: true });
    let out = "";
    for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (s) => (out += s));
    child.on("close", (code) => {
      fs.writeFileSync(path.join(logs, `${name}.log`), out);
      const tests = out.match(/^test result: .*?(\d+) passed; (\d+) failed; (\d+) ignored/m);
      const count = tests ? `, ${tests[1]}개 통과 · ${tests[2]}개 실패 · ${tests[3]}개 제외` : "";
      console.log(`${code === 0 ? "통과" : "실패"}  ${name} (${seconds(at)}${count})`);
      if (code !== 0) {
        failed += 1;
        const lines = out.slice(Math.max(0, out.search(from))).trimEnd().split(/\r?\n/);
        console.log(lines.slice(0, LINES).map((l) => `      ${l}`).join("\n"));
        if (lines.length > LINES) console.log(`      … 전체: ${path.relative(root, path.join(logs, `${name}.log`))}`);
      }
      resolve(code === 0);
    });
  });
}

// Without tests outside src/ the app itself need not be built for them: half the time.
const only = fs.existsSync(path.join(rust, "tests")) ? "" : " --lib";
// A dist of its own: the app's may be in use by a build.
const dist = path.join("src-tauri", "target", "check", "dist");
await Promise.all([
  run("tsc", root, "npx tsc --noEmit", /^/),
  run("vite", root, `npx vite build --outDir ${dist} --emptyOutDir`, /error/i),
  run("fmt", rust, "cargo fmt --all -- --check", /^/),
  run("clippy", rust, "cargo clippy --all-targets --all-features -- -D warnings", /^(error|warning)/m)
    .then((ok) => ok && run("test", rust, `cargo test --all-features${only}`, /^(failures:|error)/m)),
]);
console.log(failed ? `\n${failed}개 실패 (${seconds(started)})` : `\n모두 통과 (${seconds(started)})`);
process.exit(failed ? 1 : 0);

# Self Manager

<!--
Project instructions, set up from vibe-rust-indie (Rust side) plus the frontend rules of vibe-frontend.
General rules (coding principles, tools) come from ~/.claude/CLAUDE.md; this file only adds what is specific to this project.
-->

## About

- What it is: a personal manager app (memos, checklists, a ledger that reads payment notifications, goals, diary, daily tracker, calendar, timetable, work notes with on-device meeting transcription and summaries). No server: each profile is one SQLite file, synced through Google Drive with a row/column three-way merge (`src-tauri/src/merge.rs`). Chatbot conversations are a separate per-profile file (`chat-sync.db`) synced as `selfmanager-chat.db` with a union merge where deletes win (`src-tauri/src/chat_sync.rs`); keep them out of `live.db`, which older app versions rewrite without unknown tables.
- Crate type: Tauri 2 app. `src-tauri/` is one crate (`self-manager`, lib `self_manager_lib`) plus the path crate `src-tauri/crates/whisper-lite`; it is not a workspace. The UI is React 19 + TypeScript + Vite in `src/`. Code maps: `README.md`, `src/README.md`.
- Targets: Windows exe and Android APK from the same code.
- Not in scope: a backend server or account system, the marketing site in `site/` (unless asked), generated files in `src-tauri/gen/schemas/`.

## Environment

- Run Rust commands inside `src-tauri/`. No `rust-toolchain.toml` yet; do not add one unless asked.
- Add dependencies with `cargo add <crate>` / `npm install <pkg>`. Before adding one, check `std`, the crates in `Cargo.toml` and the packages in `package.json`. Never add a dependency for a few lines. No new UI kit, state library or styling system unless asked.
- Do not enable extra crate features unless the task needs them. The default `ai` feature builds llama.cpp and whisper.cpp (needs CMake and LLVM); `--no-default-features` builds without them.
- Android: load the build environment with `. .\scripts\android-env.ps1` once per shell. The Kotlin sources are the ones in `src-tauri/gen/android/app/src/main/java`, tracked in git; there is no second copy.

## Data safety

- Never write to the real app data folder (`%APPDATA%\com.selfmanager.app`). To inspect it, copy the files to a temp folder and read the copy.
- Never print or commit `device.json` (Google tokens) or `.env` (OAuth client id and secret).
- Do not write user rows in the background (migrations, repairs, template changes). Sync merges per column, so a background write can conflict with, or overwrite, an offline edit made on another device.
- Diary templates only pre-fill a new day's text. Editing or deleting a template must never change entries that were already written; deleting a template archives it.
- Devices may still run the previous release. A data format change must stay readable by the previous version.

## Code (Rust)

- Errors: return `Result` and use `?`. No `unwrap()` or `expect()` outside tests, examples and cases that truly cannot fail (then leave a one-line reason). Use the error crate the project already uses (`thiserror`).
- No `unsafe` unless asked. If it is needed, add a `// SAFETY:` comment explaining why it is sound.
- Do not clone just to quiet the borrow checker when borrowing works. If a clone is the simplest correct fix, say so in the reply.
- Keep public APIs small: `pub` only what other modules need.
- Table and column names that come from the frontend reach SQL text only after a check against `schema::TABLES` (see `db::table`). A new column needs both a migration and a `TABLES` entry. Commands with fixed SQL bind every value as `?`.
- `src-tauri/crates/whisper-lite` (FFI to whisper.cpp) is formatted by `cargo fmt --all` but not linted or tested by the checks below. When editing it, follow the same rules by hand, including `// SAFETY:` comments on `unsafe` blocks.
- Unit tests go in a `#[cfg(test)] mod tests` block in the same file; integration tests go in `tests/`.
- Do not silence clippy with `#[allow(...)]` unless you add a one-line reason.

## Code (TypeScript)

- One folder per menu in `src/features/<menu>/`; shared pieces in `src/components/` only if more than one screen uses them.
- TypeScript stays strict. No `any` without a one-line reason.
- Keep accessibility: a label for every input, visible focus, everything reachable by keyboard. Check layouts at phone width (375px) and desktop width (1280px).

## Checks before claiming done

Run this and quote the result:

```powershell
npm run check
```

- It runs these at once (`scripts/check.mjs`): `tsc --noEmit`, `vite build`, `cargo fmt --all -- --check`, and `cargo clippy --all-targets --all-features -- -D warnings` followed by `cargo test --all-features` (`--lib` while there is no `tests/` folder). The whole outputs are in `src-tauri/target/check/`.
- If formatting fails, run `cargo fmt --all` and re-check.
- While working, run only the tests of the module you change: `cargo test --all-features --lib merge::`.
- A test has to be able to fail through a mistake in the code: none that repeats another one's case or restates a constant. Put cases of one kind in one table, and those of a merge in one merge (`check_events` in `merge.rs`); no real waiting.
- For visible UI changes, say which screens a person should look at. `npm run app` (dev) and the built exe use the same app id, so they open the real data folder, can run migrations on it, and back it up to Drive on close. Ask the user before running either; if they agree, switch to the test profile first.
- Before a release, also run `cargo audit` and report any advisories.

## Release

- The version lives in `package.json`, `package-lock.json` (two places), `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` and `src-tauri/tauri.conf.json`. Android's versionCode is derived from it (0.4.4 becomes 4004).
- `npm run build:pc` writes the Windows installer and portable exe to `release/`. Release notes go in `release/RELEASE_NOTES_<version>.md` (git-ignored) and the GitHub release carries three files: the installer, `SelfManager.exe` and the arm64 APK.

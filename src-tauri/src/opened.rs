//! Copies of attachments handed to other programs on the PC: the ones "열기"
//! makes in the cache folder (`open/<attachment id>/<name>`), and what Windows
//! should know about a file before it is started.
//! Used by: lib.rs (`att_open`, `att_export`, deleting attachments and accounts,
//! start). A full reset deletes the whole folder itself (reset.rs).

use std::path::{Path, PathBuf};

use crate::error::Result;

/// Types that run when opened: the user is asked first.
const PROGRAMS: &[&str] = &[
    "exe",
    "msi",
    "msp",
    "bat",
    "cmd",
    "com",
    "scr",
    "pif",
    "cpl",
    "msc",
    "ps1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "ws",
    "wsf",
    "wsc",
    "sct",
    "hta",
    "chm",
    "lnk",
    "url",
    "scf",
    "reg",
    "jar",
    "xll",
    "appref-ms",
    "application",
    "settingcontent-ms",
];

/// Types that can carry a program: disk images, Office files with macros.
const CARRIERS: &[&str] = &[
    "iso", "img", "vhd", "vhdx", "docm", "dotm", "xlsm", "xltm", "xlam", "xlsb", "pptm", "potm",
    "ppsm", "ppam",
];

/// An attachment's name as a file name: characters Windows forbids, control
/// characters and those that turn the reading direction (they make "gpj.exe"
/// look like "exe.jpg") become `_`.
pub fn file_name(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    name.chars()
        .map(|c| {
            if r#"/\:*?"<>|"#.contains(c) || hidden(c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// The extension Windows goes by: it drops dots and spaces at the end of a name.
fn extension(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.trim_end_matches(['.', ' '])
        .rsplit_once('.')
        .map(|(_, e)| e.to_string())
        .unwrap_or_default()
}

/// Whether opening the file runs it.
#[cfg_attr(mobile, allow(dead_code))] // reason: a phone has no such files to run
pub fn is_program(path: &Path) -> bool {
    PROGRAMS.contains(&extension(path).as_str())
}

/// Marks a program, or a file that can carry one, as "from the internet", so
/// Windows shows its own warnings. The store keeps only the bytes, so the mark
/// the browser made is gone. Best effort: not every drive can hold it.
#[cfg_attr(mobile, allow(dead_code))] // reason: as above
pub fn mark_downloaded(path: &Path) {
    let ext = extension(path);
    if !cfg!(windows) || !(is_program(path) || CARRIERS.contains(&ext.as_str())) {
        return;
    }
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// Where the copies of attachment `id` are.
pub fn dir(cache_dir: &Path, id: i64) -> PathBuf {
    cache_dir.join("open").join(id.to_string())
}

/// Ending of a copy still being made.
const COPYING: &str = ".sm-copy";

/// The copy of the stored file `src` to open, made in `dir` if it is not there.
/// It is write-protected: an edit saved into it would never reach the
/// attachment. One that is there and differs holds edits the user saved into it
/// (older versions left it writable), so it is opened as it is, never replaced.
pub fn copy_for(src: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(name);
    if let Ok(m) = std::fs::metadata(&dest) {
        // Unreadable (a program holds it) counts as different.
        if !m.permissions().readonly() && same_content(src, &dest).unwrap_or(false) {
            mark_downloaded(&dest);
            protect(&dest);
        }
        return Ok(dest);
    }
    let tmp = dir.join(format!("{}{COPYING}", crate::db::hex_id()));
    let made = std::fs::copy(src, &tmp).and_then(|_| std::fs::rename(&tmp, &dest));
    if let Err(e) = made {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    // In this order: a write-protected file takes no mark.
    mark_downloaded(&dest);
    protect(&dest);
    Ok(dest)
}

fn protect(path: &Path) {
    if let Ok(m) = std::fs::metadata(path) {
        let mut p = m.permissions();
        p.set_readonly(true);
        let _ = std::fs::set_permissions(path, p);
    }
}

fn same_content(a: &Path, b: &Path) -> Result<bool> {
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let hash = crate::attachments::hash_file;
    Ok(hash(a)?.0 == hash(b)?.0)
}

fn files(dir: &Path) -> impl Iterator<Item = std::fs::DirEntry> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
}

/// Deletes the copies of attachment `id`, which itself is deleted. Returns the
/// name of one that is still there (a program holds it open).
pub fn forget(cache_dir: &Path, id: i64) -> Option<String> {
    let dir = dir(cache_dir, id);
    // One by one: also write-protected ones go this way on Windows.
    for e in files(&dir) {
        let _ = std::fs::remove_file(e.path());
    }
    let _ = std::fs::remove_dir_all(&dir);
    let left = files(&dir).next();
    left.map(|e| e.file_name().to_string_lossy().to_string())
}

/// At start: deletes the write-protected copies, which are only copies. Writable
/// ones are from an older version and may hold edits, so they stay.
pub fn clear(cache_dir: &Path) {
    for d in files(&cache_dir.join("open")) {
        for e in files(&d.path()) {
            let only_a_copy = e.metadata().is_ok_and(|m| m.permissions().readonly());
            if only_a_copy || e.file_name().to_string_lossy().ends_with(COPYING) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        // Fails while something is left in it.
        let _ = std::fs::remove_dir(d.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hide_nothing() {
        assert_eq!(
            file_name("회의자료 (최종).pdf"),
            "회의자료 (최종).pdf",
            "an ordinary name stays"
        );
        assert_eq!(file_name("a/b\\c:d?.txt"), "a_b_c_d_.txt");
        assert_eq!(file_name("사진\u{202E}gpj.exe\n"), "사진_gpj.exe_");
    }

    #[test]
    fn programs_are_told_from_documents() {
        for n in ["a.exe", "회의.pdf.JS", "a.bat. .", "a.settingcontent-ms"] {
            assert!(is_program(Path::new(n)), "{n}");
        }
        for n in ["a.docx", "a.pdf", "a.docm", "exe", "a.exe.png", "가.hwp"] {
            assert!(!is_program(Path::new(n)), "{n}");
        }
    }

    #[test]
    fn an_edited_copy_is_never_replaced() {
        let root = crate::db::test_dir("opened", "copy");
        let src = root.join("stored");
        std::fs::write(&src, b"original").unwrap();
        let dir = dir(&root, 7);
        let copy = copy_for(&src, &dir, "a.docx").unwrap();
        assert_eq!(copy, dir.join("a.docx"));
        assert!(std::fs::metadata(&copy).unwrap().permissions().readonly());
        // Again: the same file, not written anew.
        assert_eq!(copy_for(&src, &dir, "a.docx").unwrap(), copy);
        // As an older version left them: writable, one edited and one not.
        std::fs::write(dir.join("edited.docx"), b"my edits").unwrap();
        std::fs::write(dir.join("plain.docx"), b"original").unwrap();
        let edited = copy_for(&src, &dir, "edited.docx").unwrap();
        assert_eq!(std::fs::read(&edited).unwrap(), b"my edits");
        copy_for(&src, &dir, "plain.docx").unwrap();
        std::fs::write(dir.join("0.sm-copy"), b"or").unwrap();
        clear(&root);
        let left: Vec<_> = files(&dir).map(|e| e.file_name()).collect();
        assert_eq!(left, ["edited.docx"], "only what may hold edits stays");
    }

    #[test]
    fn a_deleted_attachments_copies_go() {
        let root = crate::db::test_dir("opened", "forget");
        let src = root.join("stored");
        std::fs::write(&src, b"x").unwrap();
        copy_for(&src, &dir(&root, 7), "a.pdf").unwrap();
        let other = copy_for(&src, &dir(&root, 8), "a.pdf").unwrap();
        assert_eq!(forget(&root, 7), None);
        assert!(!dir(&root, 7).exists());
        assert!(other.exists(), "another attachment's copy stays");
        assert_eq!(forget(&root, 9), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_is_told_that_a_program_came_from_outside() {
        let root = crate::db::test_dir("opened", "zone");
        let src = root.join("stored");
        std::fs::write(&src, b"x").unwrap();
        let zone = |name: &str| {
            let copy = copy_for(&src, &dir(&root, 7), name).unwrap();
            std::fs::read_to_string(format!("{}:Zone.Identifier", copy.display())).ok()
        };
        // On a drive without such marks there is nothing to check.
        if std::fs::write(format!("{}:t", src.display()), "x").is_err() {
            return;
        }
        assert!(zone("a.bat").is_some_and(|z| z.contains("ZoneId=3")));
        assert!(zone("a.docm").is_some());
        assert_eq!(zone("a.pdf"), None);
    }
}

//! Files from strangers: what to call them, which ones can do harm, and how to put them on the
//! disk. The app never starts one, and macOS knows of each that it came from an email.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{Error, ErrorKind, Result, Write as _},
    path::{Path, PathBuf},
};

/// Leaves room for a number within the 255 bytes that a name may have.
const LONGEST: usize = 200;

/// A name that is only a name: no folders, nothing hidden, and nothing that makes it look like
/// another kind of file than it is.
pub fn safe_name(given: &str) -> String {
    let visible: String = given
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .collect();
    // The Finder shows a colon as a slash. Some senders give the whole path.
    let name = visible.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name
        .trim_start_matches(['.', ' ', '~'])
        .trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "Untitled".into();
    }
    if name.len() <= LONGEST {
        return name.into();
    }
    let (stem, ending) = split(name);
    let ending = if ending.len() > 20 { "" } else { ending };
    let mut end = LONGEST - ending.len();
    while !stem.is_char_boundary(end.min(stem.len())) {
        end -= 1;
    }
    format!("{}{ending}", stem[..end.min(stem.len())].trim_end())
}

/// Such as the ones that make `exe.fdp` out of `pdf.exe`.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}'
    )
}

/// The ending comes with its dot.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

/// What can go wrong when a file is opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Risk {
    /// Shows something, and that is all.
    None,
    /// Runs or installs something, or changes settings.
    Program,
    /// A page, which can load more from the web and so tell the sender.
    Page,
    /// Nothing is known about this kind of file.
    Unknown,
}

const PROGRAMS: &[&str] = &[
    "action",
    "alfredworkflow",
    "apk",
    "app",
    "applescript",
    "bash",
    "bat",
    "bin",
    "bundle",
    "cdr",
    "cmd",
    "com",
    "command",
    "configprofile",
    "cpl",
    "crx",
    "csh",
    "dfont",
    "dmg",
    "doc",
    "docm",
    "dot",
    "dotm",
    "dylib",
    "exe",
    "fish",
    "hta",
    "img",
    "ipa",
    "iso",
    "jar",
    "jnlp",
    "js",
    "jse",
    "jxa",
    "kext",
    "ksh",
    "lnk",
    "mobileconfig",
    "mpkg",
    "msi",
    "node",
    "php",
    "pif",
    "pkg",
    "pl",
    "plugin",
    "pot",
    "potm",
    "ppam",
    "pps",
    "ppsm",
    "ppt",
    "pptm",
    "prefpane",
    "ps1",
    "py",
    "pyc",
    "pyw",
    "rb",
    "reg",
    "safariextz",
    "saver",
    "scpt",
    "scptd",
    "scr",
    "service",
    "sh",
    "shortcut",
    "sldm",
    "so",
    "sparsebundle",
    "sparseimage",
    "tcsh",
    "terminal",
    "tool",
    "vb",
    "vbe",
    "vbs",
    "vsix",
    "webapp",
    "wflow",
    "workflow",
    "wsf",
    "wsh",
    "xla",
    "xlam",
    "xll",
    "xls",
    "xlsm",
    "xlt",
    "xltm",
    "xlw",
    "xpi",
    "zsh",
];
const PAGES: &[&str] = &[
    "eml",
    "emlx",
    "fileloc",
    "ftploc",
    "htm",
    "html",
    "inetloc",
    "mht",
    "mhtml",
    "shtml",
    "svg",
    "svgz",
    "url",
    "webarchive",
    "webloc",
    "xht",
    "xhtml",
    "xml",
    "xsl",
    "xslt",
];
/// Everything else gets a warning. An archive only holds files, and macOS remembers for them too
/// where they came from.
const HARMLESS: &[&str] = &[
    "7z", "aac", "aif", "aiff", "avif", "bmp", "bz2", "csv", "docx", "epub", "flac", "gif", "gz",
    "heic", "heif", "ics", "jpeg", "jpg", "json", "key", "log", "m4a", "m4v", "md", "mov", "mp3",
    "mp4", "mpeg", "mpg", "numbers", "odp", "ods", "odt", "ogg", "opus", "p7s", "pages", "pdf",
    "png", "pptx", "rar", "rtf", "tar", "tgz", "tif", "tiff", "tsv", "txt", "vcf", "wav", "webm",
    "webp", "xlsx", "xz", "zip",
];

/// Goes by the end of the name, because that is what macOS goes by. What the sender says about the
/// kind of file does not count.
pub fn risk(name: &str) -> Risk {
    let ending = split(name).1.trim_start_matches('.').to_lowercase();
    let is_in = |list: &[&str]| list.contains(&ending.as_str());
    if is_in(PROGRAMS) {
        Risk::Program
    } else if is_in(PAGES) {
        Risk::Page
    } else if is_in(HARMLESS) {
        Risk::None
    } else {
        Risk::Unknown
    }
}

/// Puts a new file in this folder, next to the ones there. Returns where it is.
pub fn save(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let name = safe_name(name);
    let (stem, ending) = split(&name);
    for number in 1..1000 {
        let path = folder.join(match number {
            1 => name.clone(),
            _ => format!("{stem} {number}{ending}"),
        });
        // Never opens what is there, not even a link to somewhere else.
        let file = OpenOptions::new().write(true).create_new(true).open(&path);
        let file = match file {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            file => file?,
        };
        // First, so that there is no moment in which macOS does not know.
        let written = quarantine(&file).and_then(|()| fill(file, bytes));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
    Err(Error::new(
        ErrorKind::AlreadyExists,
        "There are too many files with this name",
    ))
}

fn fill(mut file: File, bytes: &[u8]) -> Result<()> {
    file.write_all(bytes)?;
    // A full disk or a lost network drive may only show now.
    file.sync_all()
}

/// Has macOS check the file before it is first opened, as it does for downloads.
#[cfg(target_os = "macos")]
fn quarantine(file: &File) -> Result<()> {
    use std::{os::fd::AsRawFd as _, time::UNIX_EPOCH};

    let now = UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    // Flags as browsers set them: from the web, and not yet approved by the user.
    let value = format!("0081;{now:08x};Lens;");
    // SAFETY: the file is open, and both texts live through the call.
    let result = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            c"com.apple.quarantine".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

#[cfg(not(target_os = "macos"))]
fn quarantine(_: &File) -> Result<()> {
    Ok(())
}

/// Where files are while other apps show them. Each has a folder of its own, so that it keeps its
/// name, and cannot be changed, because it does not stay.
pub struct Opened(PathBuf);

impl Opened {
    /// Forgets what was opened last time.
    pub fn new(folder: PathBuf) -> Self {
        let opened = Self(folder);
        opened.clear();
        opened
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }

    pub fn put(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        let mut random = [0; 8];
        getrandom::fill(&mut random).map_err(|error| Error::other(error.to_string()))?;
        let folder = self.0.join(format!("{:016x}", u64::from_ne_bytes(random)));
        std::fs::create_dir_all(&folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for folder in [&self.0, &folder] {
                std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        let path = save(&folder, name, bytes)?;
        let mut access = std::fs::metadata(&path)?.permissions();
        access.set_readonly(true);
        std::fs::set_permissions(&path, access)?;
        Ok(path)
    }
}

/// The name of a file that `save` made.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(OsStr::new(""));
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn names_are_only_names() {
        for (given, safe) in [
            ("plan.pdf", "plan.pdf"),
            ("Übersicht 日本 v1.2.pdf", "Übersicht 日本 v1.2.pdf"),
            ("../../.ssh/authorized_keys", "authorized_keys"),
            ("/etc/passwd", "passwd"),
            ("C:\\Users\\a\\plan.pdf", "plan.pdf"),
            ("Macintosh HD:plan.pdf", "plan.pdf"),
            ("..", "Untitled"),
            ("a/..", "Untitled"),
            (".", "Untitled"),
            ("", "Untitled"),
            (" \n ", "Untitled"),
            (".zshrc", "zshrc"),
            ("~/.zshrc", "zshrc"),
            ("a\0b\n.pdf", "ab.pdf"),
            ("report\u{202e}fdp.exe", "reportfdp.exe"),
            ("plan.pdf                      .app", "plan.pdf .app"),
            ("plan.app.", "plan.app"),
            ("plan.app\u{200b}", "plan.app"),
        ] {
            assert_eq!(safe_name(given), safe, "{given:?}");
            assert_eq!(safe_name(safe), safe);
        }
        let long = safe_name(&format!("{}.pdf", "é".repeat(300)));
        assert!(long.len() <= LONGEST && long.ends_with("é.pdf"));
        assert!(safe_name(&format!("a.{}", "é".repeat(300))).len() <= LONGEST);
    }

    #[test]
    fn warns_by_what_macos_would_do() {
        for name in [
            "Setup.DMG",
            "a.pdf.command",
            "plan.pdf .app",
            "a.docm",
            // The old ones can hold macros too, and do not say so in the name.
            "Invoice.doc",
            "a.xls",
            "x.terminal",
        ] {
            assert_eq!(risk(name), Risk::Program, "{name}");
        }
        for name in ["invoice.html", "logo.svg", "Meeting.webloc", "fwd.eml"] {
            assert_eq!(risk(name), Risk::Page, "{name}");
        }
        for name in ["plan.pdf", "IMG 1.HEIC", "all.zip", "a.app.txt"] {
            assert_eq!(risk(name), Risk::None, "{name}");
        }
        for name in ["README", "a.xyz", "a.pdf ", "a."] {
            assert_eq!(risk(name), Risk::Unknown, "{name}");
        }
        let mut all = [PROGRAMS, PAGES, HARMLESS].concat();
        all.sort_unstable();
        let count = all.len();
        all.dedup();
        assert_eq!(all.len(), count);
    }

    #[test]
    fn overwrites_nothing() {
        let folder = folder("overwrite");
        let outside = folder.join("outside");
        std::fs::write(folder.join("plan.pdf"), "mine").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, folder.join("plan 2.pdf")).unwrap();
        let path = save(&folder, "../x/plan.pdf", b"theirs").unwrap();
        assert_eq!(path, folder.join("plan 3.pdf"));
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert_eq!(std::fs::read(folder.join("plan.pdf")).unwrap(), b"mine");
        assert!(!outside.exists());
        // Other spellings of the same name are the same file on a Mac.
        let path = save(&folder, "PLAN.pdf", b"theirs").unwrap();
        assert_eq!(std::fs::read(folder.join("plan.pdf")).unwrap(), b"mine");
        assert_ne!(name_of(&path), "plan.pdf");
        assert!(save(&folder.join("missing"), "a.pdf", b"").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_knows_where_files_came_from() {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = folder("quarantine");
        let opened = Opened::new(folder.join("opened"));
        for path in [
            save(&folder, "setup.command", b"#!/bin/sh").unwrap(),
            opened.put("setup.command", b"#!/bin/sh").unwrap(),
        ] {
            assert_eq!(name_of(&path), "setup.command");
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0, "nothing is executable");
            let output = std::process::Command::new("xattr")
                .args(["-p", "com.apple.quarantine"])
                .arg(&path)
                .output()
                .unwrap();
            let value = String::from_utf8(output.stdout).unwrap();
            assert!(
                value.starts_with("0081;") && value.contains(";Lens;"),
                "{value}"
            );
        }
        // The same name twice is no problem, and all of it goes again.
        opened.put("setup.command", b"").unwrap();
        opened.clear();
        assert!(!folder.join("opened").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn takes_any_name() {
        crate::hostile::each(|text| {
            let name = safe_name(&text.repeat(20));
            assert!(!name.is_empty() && name.len() <= LONGEST, "{name}");
            assert!(!name.contains('/') && !name.starts_with('.'), "{name}");
            risk(text);
        });
    }
}

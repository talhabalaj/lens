//! A small file about what went wrong, for the person at this Mac. Nothing sends it anywhere.
//!
//! It must never hold anything out of a mailbox. So what is written is either fixed text from this
//! program, or went through `reason` or `place`, which let only known words and numbers through. The
//! message of a panic stays out: Rust puts the text that was being worked on in some of them.

use std::{
    fs::{File, OpenOptions},
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::Mutex,
};

use mail_core::Hold as _;

use jiff::{Timestamp, tz::TimeZone};

/// The file never grows beyond this. When it would, the older half goes.
const MOST: u64 = 128 * 1024;
const QUIT: &str = "Quit";

struct Log {
    file: PathBuf,
    /// Lens tries again every few seconds, and once is enough to know.
    last_problem: String,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

pub fn file() -> PathBuf {
    crate::settings::folder().join("lens.log")
}

/// Opens the log and notes from now on where the program breaks.
pub fn start() {
    let file = file();
    let crashed = last_line(&file).is_some_and(|line| !line.ends_with(QUIT));
    *LOG.hold() = Some(Log {
        file,
        last_problem: String::new(),
    });
    if crashed {
        note("The last run ended without quitting: a crash, or the Mac was switched off");
    }
    write(&format!("Started, version {}", env!("CARGO_PKG_VERSION")));
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let at = panic.location().map_or("an unknown place".into(), |it| {
            format!("{}:{}", place(it.file()), it.line())
        });
        // The names of functions, which say nothing about any message.
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        write(&format!("Crash at {at}{}", ours(&trace)));
        usual(panic);
    }));
}

pub fn quit() {
    note(QUIT);
}

/// Fixed text only. This is what keeps mail out of here.
pub fn note(what: &'static str) {
    write(what);
}

/// Something did not work, for this reason in the words of an error. Again and again counts once.
pub fn problem(what: &'static str, error: &str) {
    let line = format!("{what}: {}", reason(error));
    if let Some(log) = &mut *lock() {
        if log.last_problem == line {
            return;
        }
        log.last_problem.clone_from(&line);
    }
    write(&line);
}

/// After this the same problem is news again.
pub fn solved() {
    if let Some(log) = &mut *lock() {
        log.last_problem.clear();
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Log>> {
    // Also after a crash on another thread, which is when it matters.
    LOG.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write(what: &str) {
    if let Some(log) = &*lock() {
        let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
        let now = now.strftime("%Y-%m-%d %H:%M:%S").to_string();
        // There is nobody to tell when this fails.
        let _ = append(&log.file, &format!("{now} {what}\n"));
    }
}

fn append(file: &Path, line: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true).read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut open = options.open(file)?;
    if open.metadata()?.len() + line.len() as u64 > MOST {
        shorten(file, &mut open)?;
    }
    open.write_all(line.as_bytes())
}

/// Keeps the newer half, from the start of a line.
fn shorten(file: &Path, open: &mut File) -> std::io::Result<()> {
    let length = open.metadata()?.len();
    open.seek(SeekFrom::Start(length.saturating_sub(MOST / 2)))?;
    let mut kept = vec![];
    open.take(MOST / 2).read_to_end(&mut kept)?;
    let start = kept.iter().position(|&byte| byte == b'\n');
    let kept = start.map_or(&[][..], |at| &kept[at + 1..]);
    // The file stays the same one, so what is open still leads to it.
    std::fs::write(file, kept)
}

fn last_line(file: &Path) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    text.lines().last().map(Into::into)
}

/// What an error is about, without what it says. Errors can quote what Gmail answered, the name of a
/// file, or an address.
fn reason(error: &str) -> String {
    const KNOWN: &[&str] = &[
        "Can't reach Gmail",
        "Database error",
        "Keychain",
        "Signed out",
        "Sign-in timed out",
        "Can't open",
        "Can't read",
        "Can't start login",
        "Google ended the login",
        "Google did not accept the sign-in",
        "Google did not return a lasting login",
        "Gmail did not accept",
        "Gmail sent a broken file",
        "Sign in again",
        "This file is no longer in Gmail",
    ];
    if let Some(rest) = error.strip_prefix("Gmail error ") {
        let digits: String = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        return format!("Gmail error {digits}");
    }
    let known = KNOWN.iter().find(|known| error.starts_with(**known));
    known.map_or("another reason", |known| *known).into()
}

/// A file of source code, without the folders on the Mac that built it, which can name a person.
fn place(file: &str) -> String {
    let parts: Vec<_> = file.split(['/', '\\']).collect();
    let ours = |part: &&str| matches!(*part, "app" | "mail-core");
    let start = match parts.iter().position(|part| *part == "src") {
        // The name of the package is before it, unless that is the folder of all packages.
        Some(at) if at > 0 && parts.len() > at + 2 && parts[at - 1] == "registry" => at + 2,
        _ => parts
            .iter()
            .rposition(ours)
            .unwrap_or(parts.len().saturating_sub(3)),
    };
    parts[start..].join("/")
}

/// The functions of this program in a backtrace, newest first.
fn ours(trace: &str) -> String {
    let names = trace.lines().filter_map(|line| {
        let (number, name) = line.trim().split_once(": ")?;
        number.parse::<u32>().ok()?;
        let is_ours = ["app::", "mail_core::", "<app::", "<mail_core::"];
        is_ours
            .iter()
            .any(|it| name.starts_with(it))
            .then_some(name)
    });
    let names = names.filter(|name| !name.starts_with("app::log::"));
    names.take(12).map(|name| format!("\n    {name}")).collect()
}

#[cfg(test)]
mod tests {
    use super::{MOST, append, last_line, ours, place, reason};

    #[test]
    fn says_nothing_that_was_in_a_mailbox() {
        assert_eq!(
            reason("Gmail error 403: bo@x.example may not read “Your salary”"),
            "Gmail error 403"
        );
        assert_eq!(reason("Gmail error bo@x.example"), "Gmail error ");
        assert_eq!(
            reason("Database error: constraint failed: bo@x.example"),
            "Database error"
        );
        assert_eq!(
            reason("Can't open /Users/bo/mail.db: not found"),
            "Can't open"
        );
        assert_eq!(reason("ya29.token-of-bo"), "another reason");
        assert_eq!(reason("Can't reach Gmail"), "Can't reach Gmail");
    }

    #[test]
    fn names_the_code_and_not_who_built_it() {
        assert_eq!(place("app/src/lens.rs"), "app/src/lens.rs");
        assert_eq!(
            place("/Users/bo/lens/mail-core/src/a.rs"),
            "mail-core/src/a.rs"
        );
        assert_eq!(
            place("/Users/bo/.cargo/registry/src/index.crates.io-19/gpui-1.0/src/window/a.rs"),
            "gpui-1.0/src/window/a.rs"
        );
        assert_eq!(
            place("/rustc/90b35a/library/core/src/str/mod.rs"),
            "src/str/mod.rs"
        );
        assert_eq!(place("main.rs"), "main.rs");
        let trace = "   0: std::backtrace::force\n             at /Users/bo/x.rs:1:2\n\
                     \x20  1: app::log::start::{{closure}}\n   2: app::lens::render\n\
                     \x20  3: mail_core::sync::follow\n             at /Users/bo/y.rs:1:2\n";
        assert_eq!(
            ours(trace),
            "\n    app::lens::render\n    mail_core::sync::follow"
        );
    }

    #[test]
    fn stays_small() {
        let file = std::env::temp_dir().join(format!("lens-log-{}/a.log", std::process::id()));
        assert_eq!(last_line(&file), None);
        for number in 0..6000 {
            let line = format!("{number:04} Something did not work, and this says what\n");
            append(&file, &line).unwrap();
            assert!(std::fs::metadata(&file).unwrap().len() <= MOST);
        }
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.len() as u64 > MOST / 3);
        // Whole lines, and the newest ones.
        assert!(text.lines().all(|line| line.ends_with("this says what")));
        assert!(last_line(&file).unwrap().starts_with("5999 "));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}

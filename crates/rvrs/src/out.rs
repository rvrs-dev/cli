//! The terminal is where text from the network meets something that acts on it. A PTR name, a
//! TXT record, a holder's name at a registry, a looking glass's page and a report another install
//! sent can all carry escape sequences: a window title, a link that reads as another, a write to
//! the clipboard (OSC 52) on terminals that allow it. So everything rvrs prints goes through
//! [`guard`], wherever the text came from, and a source added later is covered without anyone
//! finding it. Stored runs and `--json` keep their text as it came: inside a JSON string the
//! guard's `\uXXXX` is the same character.
//!
//! The crate's `print!`, `println!`, `eprint!` and `eprintln!` are the macros below, which shadow
//! the standard ones. A write to a locked handle goes through [`stdout`]. The live region in
//! `term.rs` guards its lines, and the Console cleans its buffer with [`clean_buffer`] before a
//! frame is drawn. What rvrs writes past the guard on purpose is its own cursor codes in
//! `term.rs` and the Console's clipboard write.
//!
//! rvrs's own color and erase-line codes carry [`mark`], a token only this process knows, made
//! of characters a terminal draws with no width. The guard lets a code through only behind it and
//! takes the token out, so a code that came in with text from the network is escaped however much
//! it looks like one of rvrs's.

use std::borrow::Cow;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::sync::OnceLock;

/// `print!` through the guard.
macro_rules! print {
    ($($arg:tt)*) => {
        ::std::print!("{}", $crate::out::guard(&::std::format!($($arg)*)))
    };
}

/// `println!` through the guard.
macro_rules! println {
    () => {
        ::std::println!()
    };
    ($($arg:tt)*) => {
        ::std::println!("{}", $crate::out::guard(&::std::format!($($arg)*)))
    };
}

/// `eprint!` through the guard.
macro_rules! eprint {
    ($($arg:tt)*) => {
        ::std::eprint!("{}", $crate::out::guard(&::std::format!($($arg)*)))
    };
}

/// `eprintln!` through the guard.
macro_rules! eprintln {
    () => {
        ::std::eprintln!()
    };
    ($($arg:tt)*) => {
        ::std::eprintln!("{}", $crate::out::guard(&::std::format!($($arg)*)))
    };
}

/// The token rvrs's own terminal codes carry: 32 characters of no width, from 64 random bits
/// this process drew when it started. Tests use none, so they read the codes as they are.
pub fn mark() -> &'static str {
    static MARK: OnceLock<String> = OnceLock::new();
    MARK.get_or_init(|| {
        if cfg!(test) {
            return String::new();
        }
        // RandomState is keyed by the system's random source for each process.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(std::process::id().into());
        let bits = hasher.finish();
        const DIGITS: [char; 4] = ['\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}'];
        (0..32)
            .map(|index| DIGITS[((bits >> (2 * index)) & 3) as usize])
            .collect()
    })
}

/// Text a terminal shows and doesn't act on. rvrs's own colors (SGR with the codes it uses) and
/// erase-line pass behind [`mark`], and so does a carriage return at the start, which redraws a
/// progress line. Every other control character, DEL, the C1 controls and the bidirectional
/// overrides become `\uXXXX`.
pub fn guard(text: &str) -> Cow<'_, str> {
    guard_with(text, mark())
}

fn guard_with<'a>(text: &'a str, mark: &str) -> Cow<'a, str> {
    let acts = |(index, character): (usize, char)| {
        character == '\x1b' || escaped(character) || (character == '\r' && index > 0)
    };
    let marked = !mark.is_empty() && text.contains(mark);
    if !marked && !text.char_indices().any(acts) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    let mut first = true;
    while let Some(character) = rest.chars().next() {
        // A code of rvrs's own: the token, then the code. The token goes, the code stays.
        if !mark.is_empty() && rest.starts_with(mark) {
            let after = &rest[mark.len()..];
            match own_sequence(after) {
                Some(length) => {
                    out.push_str(&after[..length]);
                    rest = &after[length..];
                }
                None => rest = after,
            }
            first = false;
            continue;
        }
        if character == '\x1b' && mark.is_empty() {
            if let Some(length) = own_sequence(rest) {
                out.push_str(&rest[..length]);
                rest = &rest[length..];
                first = false;
                continue;
            }
        }
        if (character == '\r' && !first) || character == '\x1b' || escaped(character) {
            out.push_str(&format!("\\u{:04x}", u32::from(character)));
        } else {
            out.push(character);
        }
        rest = &rest[character.len_utf8()..];
        first = false;
    }
    Cow::Owned(out)
}

/// Whether a terminal could act on a character. Newline and tab are text. A carriage return is
/// judged by [`guard`], since rvrs writes one at the start of a progress line.
fn escaped(character: char) -> bool {
    match character {
        '\n' | '\t' | '\r' => false,
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' => true,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => true,
        _ => false,
    }
}

/// The length of an escape sequence of rvrs's own at the start of `text`: a color, `ESC [ … m`,
/// whose codes are ones `style.rs` writes, or erase-line, `ESC [ K`.
fn own_sequence(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(1) != Some(&b'[') {
        return None;
    }
    let end = bytes[2..]
        .iter()
        .position(|byte| !(byte.is_ascii_digit() || *byte == b';'))
        .map(|offset| offset + 2)?;
    let parameters = &text[2..end];
    match bytes[end] {
        b'K' if parameters.is_empty() => Some(end + 1),
        b'm' if parameters.split(';').all(own_color) => Some(end + 1),
        _ => None,
    }
}

/// A color code rvrs writes: reset, bold, dim, normal intensity, a foreground color or the
/// default one. Concealed and blinking text, reverse video and extended colors are no codes of
/// rvrs's, so text that carries them is escaped.
fn own_color(code: &str) -> bool {
    matches!(
        code.parse::<u8>(),
        Ok(0 | 1 | 2 | 22 | 30..=37 | 39 | 90..=97)
    ) || code.is_empty()
}

/// A handle that guards each line it is given before it reaches the terminal, for code that
/// writes to a locked stdout.
pub struct Guarded<W: Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: Write> Guarded<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            pending: Vec::new(),
        }
    }

    fn write_lines(&mut self, all: bool) -> io::Result<()> {
        let cut = if all {
            self.pending.len()
        } else {
            match self.pending.iter().rposition(|byte| *byte == b'\n') {
                Some(newline) => newline + 1,
                None => return Ok(()),
            }
        };
        let text: Vec<u8> = self.pending.drain(..cut).collect();
        let text = String::from_utf8_lossy(&text);
        self.inner.write_all(guard(&text).as_bytes())
    }
}

impl<W: Write> Write for Guarded<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buffer);
        self.write_lines(false)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.write_lines(true)?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for Guarded<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// stdout, locked and guarded.
pub fn stdout() -> Guarded<io::StdoutLock<'static>> {
    Guarded::new(io::stdout().lock())
}

/// The Console's frame, cleaned before it is drawn: a cell that holds a character a terminal
/// would act on shows `\u{FFFD}` instead.
#[cfg(feature = "console")]
pub fn clean_buffer(buffer: &mut ratatui::buffer::Buffer) {
    for cell in buffer.content.iter_mut() {
        if cell
            .symbol()
            .chars()
            .any(|character| character == '\x1b' || character == '\r' || escaped(character))
        {
            cell.set_symbol("\u{FFFD}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_without_controls_passes_untouched() {
        assert!(matches!(guard("3 hops · 12.4 ms"), Cow::Borrowed(_)));
        assert_eq!(guard("a\tb\n"), "a\tb\n");
    }

    #[test]
    fn rvrs_colors_and_erase_line_pass() {
        let painted = "\x1b[1;32mReached\x1b[0m \x1b[2mp50\x1b[0m";
        assert_eq!(guard(painted), painted);
        assert_eq!(guard("\r\x1b[K"), "\r\x1b[K");
        assert_eq!(guard("\r12% \x1b[K"), "\r12% \x1b[K");
    }

    /// Outside tests every code of rvrs's own carries the token, and one without it is escaped:
    /// a color or an erase-line that came in with a hostname or a TXT record does nothing.
    #[test]
    fn a_code_without_the_token_is_escaped_however_it_looks() {
        let mark = "\u{200B}\u{2060}\u{200C}";
        let painted = format!("{mark}\x1b[31mlost{mark}\x1b[0m");
        assert_eq!(guard_with(&painted, mark), "\x1b[31mlost\x1b[0m");
        assert_eq!(
            guard_with("evil\x1b[31m red\x1b[0m\x1b[K", mark),
            "evil\\u001b[31m red\\u001b[0m\\u001b[K"
        );
        let progress = format!("\r12% {mark}\x1b[K");
        assert_eq!(guard_with(&progress, mark), "\r12% \x1b[K");
        // A token alone, or one before a code that isn't rvrs's, leaves nothing behind it.
        assert_eq!(
            guard_with(&format!("a{mark}b{mark}\x1b]52;c;x\x07"), mark),
            "ab\\u001b]52;c;x\\u0007"
        );
    }

    #[test]
    fn what_a_terminal_would_act_on_is_escaped() {
        assert_eq!(guard("\x1b]52;c;aGk=\x07"), "\\u001b]52;c;aGk=\\u0007");
        assert_eq!(guard("\x1b]0;title\x1b\\"), "\\u001b]0;title\\u001b\\");
        assert_eq!(guard("a\x1b[2Jb"), "a\\u001b[2Jb");
        assert_eq!(guard("\x1b[8mhidden"), "\\u001b[8mhidden");
        assert_eq!(guard("\x1b[38;5;0m"), "\\u001b[38;5;0m");
        assert_eq!(guard("evil\rgood"), "evil\\u000dgood");
        assert_eq!(guard("\u{202e}gnp.exe"), "\\u202egnp.exe");
        assert_eq!(guard("\u{9b}31m"), "\\u009b31m");
        assert_eq!(guard("\x7f"), "\\u007f");
    }

    #[test]
    fn a_guarded_handle_guards_whole_lines_however_they_are_written() {
        let mut out = Guarded::new(Vec::new());
        out.write_all(b"one \x1b").unwrap();
        out.write_all(b"]52;c;x\x07 two\nthree").unwrap();
        out.flush().unwrap();
        let written = String::from_utf8(out.inner.clone()).unwrap();
        assert_eq!(written, "one \\u001b]52;c;x\\u0007 two\nthree");
    }

    #[cfg(feature = "console")]
    #[test]
    fn the_consoles_frame_holds_nothing_a_terminal_acts_on() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 1));
        buffer.set_string(
            0,
            0,
            "a\x1b]52;c;x\x07\u{202e}b",
            ratatui::style::Style::default(),
        );
        buffer.content[3].set_symbol("\x1b");
        clean_buffer(&mut buffer);
        for cell in &buffer.content {
            assert!(
                !cell.symbol().chars().any(|c| c == '\x1b' || escaped(c)),
                "{:?}",
                cell.symbol()
            );
        }
    }

    /// Everything rvrs prints goes through the guard. A write to the terminal that doesn't is
    /// marked `Past the guard` on the line before it, with the reason.
    #[test]
    fn every_write_to_the_terminal_goes_through_the_guard() {
        fn files(folder: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    files(&path, out);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    out.push(path);
                }
            }
        }
        let mut all = Vec::new();
        files(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut all,
        );
        let direct = [
            "io::stdout().lock()",
            "io::stdout().write",
            "io::stderr().lock()",
            "io::stderr().write",
            "::std::print",
            "::std::eprint",
            "std::io::stdout();",
        ];
        let mut found = Vec::new();
        for path in all {
            if path.ends_with("out.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                let marked = index > 0 && lines[index - 1].contains("Past the guard");
                if direct.iter().any(|needle| line.contains(needle)) && !marked {
                    found.push(format!("{}:{}: {}", path.display(), index + 1, line.trim()));
                }
            }
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn inside_json_the_escape_is_the_same_string() {
        let value = serde_json::json!({ "hostname": "a\u{202e}b\u{85}c" });
        let printed = serde_json::to_string(&value).unwrap();
        let guarded = guard(&printed).into_owned();
        let read: serde_json::Value = serde_json::from_str(&guarded).unwrap();
        assert_eq!(read, value);
    }
}

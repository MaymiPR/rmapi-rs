//! Lines of Markdown as a page's typed text holds them: headings, lists, check boxes, bold and italic.
//!
//! Bold and italic on the tablet are codes inside the text, each taking one id like a character: 1 bold on, 2 bold
//! off, 3 italic on, 4 italic off. Here each code is a private-use character (U+E001 to U+E004), so a diff of the
//! text treats it like a letter.

pub(crate) use super::super::v6::span_md;

pub(crate) const BOLD_ON: u32 = 1;
pub(crate) const BOLD_OFF: u32 = 2;
pub(crate) const ITALIC_ON: u32 = 3;
pub(crate) const ITALIC_OFF: u32 = 4;
const CODE_BASE: u32 = 0xE000;

/// A character with its bold and italic.
pub(crate) type Styled = (char, bool, bool);

pub(crate) fn code_char(code: u32) -> char {
    char::from_u32(CODE_BASE + code).unwrap_or('\u{E000}')
}

pub(crate) fn char_code(c: char) -> Option<u32> {
    let n = (c as u32).wrapping_sub(CODE_BASE);
    (0 < n && n < 256).then_some(n)
}

/// One line: its indent, what kind of line it is, and its text.
pub(crate) struct Line<'a> {
    pub(crate) indent: &'a str,
    pub(crate) heading: Option<usize>,
    /// Some(ticked) for a check box
    pub(crate) check: Option<bool>,
    pub(crate) bullet: bool,
    pub(crate) number: bool,
    pub(crate) text: &'a str,
}

/// Reads a line as the pattern
/// `^([\t ]*)(?:(#{1,3}) |(- \[([ xX])\] )|([-*+] )|(\d+[.)] ))?(.*)$` does: an indent, then at most one of a
/// heading, a check box, a bullet or a number, each followed by a space, then the text.
pub(crate) fn parse_line(line: &str) -> Line<'_> {
    let rest = line.trim_start_matches(['\t', ' ']);
    let indent = &line[..line.len() - rest.len()];
    let mut l = Line { indent, heading: None, check: None, bullet: false, number: false, text: rest };
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    let b = rest.as_bytes();
    if (1..=3).contains(&hashes) && b.get(hashes) == Some(&b' ') {
        l.heading = Some(hashes);
        l.text = &rest[hashes + 1..];
    } else if b.len() >= 6 && b.starts_with(b"- [") && matches!(b[3], b' ' | b'x' | b'X') && &b[4..6] == b"] " {
        l.check = Some(b[3] != b' ');
        l.text = &rest[6..];
    } else if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        l.bullet = true;
        l.text = &rest[2..];
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && matches!(b.get(digits), Some(b'.' | b')')) && b.get(digits + 1) == Some(&b' ') {
            l.number = true;
            l.text = &rest[digits + 2..];
        }
    }
    l
}

/// Inline marks: `***x***`, `___x___`, `**x**`, `__x__`, `*x*`, `_x_`, with no space just inside the marks (the
/// pattern `(\*\*\*|___|\*\*|__|\*|_)(?=\S)(.+?)(?<=\S)\1`, matched left to right). Returns (start, end, mark
/// length) in chars.
fn inline_matches(s: &[char]) -> Vec<(usize, usize, usize)> {
    const MARKS: [&str; 6] = ["***", "___", "**", "__", "*", "_"];
    let mut out = Vec::new();
    let mut i = 0;
    'scan: while i < s.len() {
        for m in MARKS {
            let mk: Vec<char> = m.chars().collect();
            let n = mk.len();
            if s.len() < i + n || s[i..i + n] != mk[..] {
                continue;
            }
            let inner = i + n;
            if inner >= s.len() || s[inner].is_whitespace() {
                continue;
            }
            // lazy: the first end that closes the match
            let mut e = inner + 1;
            while e + n <= s.len() {
                if s[e..e + n] == mk[..] && !s[e - 1].is_whitespace() {
                    out.push((i, e + n, n));
                    i = e + n;
                    continue 'scan;
                }
                e += 1;
            }
        }
        i += 1;
    }
    out
}

/// Markdown bold and italic as [(char, bold, italic)]. `_` only counts at word edges.
pub(crate) fn styled_chars(md: &str) -> Vec<Styled> {
    let s: Vec<char> = md.chars().collect();
    styled(&s, false, false)
}

fn styled(s: &[char], bold: bool, italic: bool) -> Vec<Styled> {
    let mut out = Vec::new();
    let mut pos = 0;
    for (start, end, n) in inline_matches(s) {
        if s[start] == '_'
            && ((start > 0 && s[start - 1].is_alphanumeric()) || (end < s.len() && s[end].is_alphanumeric()))
        {
            continue;
        }
        if start < pos {
            continue;
        }
        out.extend(s[pos..start].iter().map(|c| (*c, bold, italic)));
        let b = bold || n >= 2;
        let it = italic || n == 1 || n == 3;
        out.extend(styled(&s[start + n..end - n], b, it));
        pos = end;
    }
    out.extend(s[pos..].iter().map(|c| (*c, bold, italic)));
    out
}

/// A line without its bold and italic marks.
pub(crate) fn strip_inline(text: &str) -> String {
    // `(\*\*\*|\*\*|\*)(.+?)\1` replaced by its inside: done by hand, the pattern needs a backreference
    let s: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    'scan: while i < s.len() {
        for n in [3usize, 2, 1] {
            if i + n <= s.len() && s[i..i + n].iter().all(|c| *c == '*') {
                let mut e = i + n + 1;
                while e + n <= s.len() {
                    if s[e..e + n].iter().all(|c| *c == '*') {
                        out.extend(&s[i + n..e]);
                        i = e + n;
                        continue 'scan;
                    }
                    e += 1;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// [(char, bold, italic)] as Markdown, the marks around each run's words (spaces stay outside).
pub(crate) fn chars_to_md(chars: &[Styled]) -> String {
    let mut spans: Vec<(String, bool, bool)> = Vec::new();
    for &(c, b, i) in chars {
        match spans.last_mut() {
            Some(last) if last.1 == b && last.2 == i => last.0.push(c),
            _ => spans.push((c.to_string(), b, i)),
        }
    }
    spans.iter().map(|(text, b, i)| span_md(text, *b, *i)).collect()
}

/// One line of Markdown as text with the tablet's formatting codes, starting and ending plain.
pub(crate) fn md_to_tokens(md: &str) -> String {
    let mut out = String::new();
    let (mut bold, mut italic) = (false, false);
    let mut chars = styled_chars(md);
    chars.push(('\0', false, false));
    let last = chars.len() - 1;
    for (k, (c, b, i)) in chars.into_iter().enumerate() {
        if italic && !i {
            out.push(code_char(ITALIC_OFF));
        }
        if bold && !b {
            out.push(code_char(BOLD_OFF));
        }
        if b && !bold {
            out.push(code_char(BOLD_ON));
        }
        if i && !italic {
            out.push(code_char(ITALIC_ON));
        }
        bold = b;
        italic = i;
        if k != last {
            out.push(c);
        }
    }
    out
}

/// The codes in `tokens` applied: [(char, bold, italic)] and the state at the end.
pub(crate) fn tokens_state(tokens: &str, mut bold: bool, mut italic: bool) -> (Vec<Styled>, (bool, bool)) {
    let mut chars = Vec::new();
    for c in tokens.chars() {
        match char_code(c) {
            Some(BOLD_ON) => bold = true,
            Some(BOLD_OFF) => bold = false,
            Some(ITALIC_ON) => italic = true,
            Some(ITALIC_OFF) => italic = false,
            Some(_) => {}
            None => chars.push((c, bold, italic)),
        }
    }
    (chars, (bold, italic))
}

/// The list level of an indent: tabs, or two or four spaces a level; at most 2.
pub(crate) fn indent_level(ws: &str) -> usize {
    let tabs = ws.matches('\t').count();
    let spaces = ws.chars().filter(|c| *c != '\t').count();
    (tabs + if spaces >= 4 { spaces / 4 } else { spaces / 2 }).min(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks() {
        let s = styled_chars("a **b** *c* ***d*** snake_case _e_");
        let bold: String = s.iter().filter(|c| c.1 && !c.2).map(|c| c.0).collect();
        let italic: String = s.iter().filter(|c| c.2 && !c.1).map(|c| c.0).collect();
        let both: String = s.iter().filter(|c| c.1 && c.2).map(|c| c.0).collect();
        // as in Python: the `_` of snake_case opens a match up to the last `_`, which is dropped (not at a word edge)
        assert_eq!((bold.as_str(), italic.as_str(), both.as_str()), ("b", "c", "d"));
        assert_eq!(chars_to_md(&s), "a **b** *c* ***d*** snake_case _e_");
        assert_eq!(styled_chars("x _e_ y")[2], ('e', false, true));
        assert_eq!(strip_inline("a **b** *c* ***d***"), "a b c d");
        assert_eq!(styled_chars("** not bold**").iter().filter(|c| c.1).count(), 0);
        let t = md_to_tokens("x **y**");
        assert_eq!(t, format!("x {}y{}", code_char(1), code_char(2)));
        let (chars, end) = tokens_state(&t, false, false);
        assert_eq!(chars_to_md(&chars), "x **y**");
        assert_eq!(end, (false, false));
        assert_eq!((char_code(code_char(3)), char_code('a'), char_code('\u{E000}')), (Some(3), None, None));
    }

    #[test]
    fn lines() {
        let l = parse_line("\t- [x] Done **now**");
        assert_eq!((l.indent, l.check, l.text), ("\t", Some(true), "Done **now**"));
        assert_eq!(parse_line("## Head").heading, Some(2));
        assert!(parse_line("12. item").number && parse_line("* item").bullet);
        assert_eq!(indent_level("    "), 1);
        assert_eq!(indent_level("\t\t\t"), 2);
        // what the pattern leaves as text
        for (line, indent, text) in [
            ("#### four", "", "#### four"),
            ("#no space", "", "#no space"),
            ("- [x]x", "", "[x]x"),
            ("- [y] other", "", "[y] other"),
            ("  3) three", "  ", "three"),
            ("12.x", "", "12.x"),
            ("   ", "   ", ""),
            ("", "", ""),
        ] {
            let l = parse_line(line);
            assert_eq!((l.indent, l.text), (indent, text), "{line:?}");
        }
        let l = parse_line("- [X] done");
        assert_eq!((l.check, l.bullet, l.text), (Some(true), false, "done"));
        let l = parse_line("- [x]x");
        assert!(l.bullet && l.check.is_none());
        assert!(parse_line("3) three").number);
    }
}

//! The last lines that a run showed in its terminal, as a terminal would show them when it
//! ended: what the end of its output, which `script` relayed outside the sandbox, comes to.

use std::num::NonZeroU16;

/// How many lines a failed run carries.
pub const LINES: usize = 20;

/// How wide the terminal is that they are drawn in: no session's is wider.
const COLUMNS: NonZeroU16 = NonZeroU16::new(200).unwrap();

/// How many rows it has. The kept output may be longer than the screen; then the end of
/// it is what remains on it, as in a real terminal.
const ROWS: NonZeroU16 = NonZeroU16::new(200).unwrap();

/// What `script` writes first and last in its log, around the output.
const STARTED: &[u8] = b"Script started on ";
const DONE: &[u8] = b"\nScript done on ";

/// The last lines, without empty ones; empty if nothing was kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Last(pub Vec<String>);

/// The last [`LINES`] lines that are not empty, of a terminal that was shown `bytes`. They
/// may begin anywhere, also in the middle of an escape sequence or a character.
pub fn last_lines(bytes: &[u8]) -> Last {
    let mut terminal = vt100::Parser::new(ROWS, COLUMNS, 0);
    terminal.process(output(bytes));
    let rows = terminal.screen().rows(0, COLUMNS.get());
    let lines: Vec<_> = rows
        .map(|row| row.trim_end().to_owned())
        .filter(|row| !row.trim().is_empty())
        .collect();
    let skipped = lines.len().saturating_sub(LINES);
    Last(lines.into_iter().skip(skipped).collect())
}

/// The output in `script`'s log, without its first line and its last, which tell when it
/// started and ended.
fn output(log: &[u8]) -> &[u8] {
    let log = match log.strip_prefix(STARTED) {
        Some(rest) => rest
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(&[][..], |end| &rest[end + 1..]),
        None => log,
    };
    let done = log.windows(DONE.len()).rposition(|window| window == DONE);
    done.map_or(log, |done| &log[..done])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(bytes: &[u8]) -> Vec<String> {
        last_lines(bytes).0
    }

    #[test]
    fn plain_output_is_its_lines() {
        assert_eq!(
            lines(b"No conversation found\r\n"),
            ["No conversation found"]
        );
        assert_eq!(lines(b""), Vec::<String>::new());
        assert_eq!(lines(b"\r\n\r\n  \r\n"), Vec::<String>::new());
        assert_eq!(lines(b"a\r\n\r\nb"), ["a", "b"]);
    }

    #[test]
    fn only_the_last_lines_are_kept() {
        let text: String = (1..=500).map(|n| format!("line {n}\r\n")).collect();
        let kept = lines(text.as_bytes());
        let expected: Vec<_> = (481..=500).map(|n| format!("line {n}")).collect();
        assert_eq!(kept, expected);
    }

    #[test]
    fn redraws_come_to_what_was_drawn_last() {
        // A progress line drawn over with \r, a line erased and written again, colours.
        let drawn = b"10%\r50%\r100%\r\n\x1b[31mred\x1b[0m\r\nold text\r\x1b[2Knew\r\n";
        assert_eq!(lines(drawn), ["100%", "red", "new"]);
        // A screen cleared, and the cursor moved up to overwrite.
        let cleared = b"gone\r\n\x1b[2J\x1b[Hfirst\r\nsecond\r\n\x1b[2Aagain";
        assert_eq!(lines(cleared), ["again", "second"]);
    }

    #[test]
    fn titles_and_other_commands_to_the_terminal_are_not_text() {
        let titled = b"\x1b]0;claude: my title\x07Error: no conversation\r\n\x1b]8;;http://x\x1b\\";
        assert_eq!(lines(titled), ["Error: no conversation"]);
    }

    #[test]
    fn a_tail_may_begin_in_the_middle_of_anything() {
        // The end of a colour, and the end of an ö.
        assert_eq!(lines(b"1;32mok\r\n"), ["1;32mok"]);
        assert_eq!(lines(b"\xb6k\r\nfine\r\n"), ["k", "fine"]);
        assert_eq!(lines(b"5;7Hx\r\n"), ["5;7Hx"]);
    }

    #[test]
    fn what_script_says_around_the_output_is_left_out() {
        let log = b"Script started on 2026-12-26 22:03:33+01:00 [COMMAND=\"x\"]\n\
                    printf: usage\r\n\r\nScript done on 2026-12-26 22:03:33+01:00 \
                    [COMMAND_EXIT_CODE=\"3\"]\n";
        assert_eq!(lines(log), ["printf: usage"]);
        let cut = b"tarted on 2026\r\nlast words\r\n";
        assert_eq!(lines(cut), ["tarted on 2026", "last words"]);
        assert_eq!(
            lines(b"Script started on never ending"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_long_line_wraps_at_the_width_of_the_terminal() {
        let long = "x".repeat(300);
        let kept = lines(long.as_bytes());
        assert_eq!(kept.concat(), long, "it wraps");
        assert!(kept.iter().all(|line| line.len() <= 200));
    }
}

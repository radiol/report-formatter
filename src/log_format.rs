//! Line format of the log file.
//!
//! The log is written with CRLF so that every Windows editor (including the
//! old Notepad) shows one entry per line.

pub const LINE_END: &str = "\r\n";

/// `2026-12-14 12:05:53 INFO  message`. Continuation lines of a multi-line
/// message are indented so that each entry stays easy to spot.
pub fn log_line(timestamp: &str, level: &str, message: &str) -> String {
    let message = message.replace("\r\n", "\n");
    let mut lines = message.split('\n');
    let first = lines.next().unwrap_or_default();
    let mut out = format!("{timestamp} {level:<5} {first}{LINE_END}");
    for line in lines {
        out.push_str("    ");
        out.push_str(line);
        out.push_str(LINE_END);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_ends_with_crlf() {
        assert_eq!(
            log_line("2026-12-14 12:05:53", "INFO", "起動しました"),
            "2026-12-14 12:05:53 INFO  起動しました\r\n"
        );
    }

    #[test]
    fn multi_line_message_is_indented() {
        assert_eq!(
            log_line("T", "ERROR", "a\nb\r\nc"),
            "T ERROR a\r\n    b\r\n    c\r\n"
        );
    }
}

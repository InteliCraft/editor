//! The terminal: Ghostty's libghostty-vt emulator behind Intelicraft views.

pub use ghostty_vt as vt;

#[cfg(test)]
mod tests {
    use ghostty_vt::{
        fmt::{Formatter, FormatterOptions},
        terminal::{Options, Terminal},
    };

    #[test]
    fn libghostty_vt_parses_output() {
        assert_eq!(ghostty_vt::build_info::pinned_version(), "1.0.1");
        let mut terminal = Terminal::new(Options {
            cols: 20,
            rows: 3,
            max_scrollback: 0,
        })
        .unwrap();
        terminal.vt_write(b"hello\r\n\x1b[31mred\x1b[0m");
        let mut formatter = Formatter::new(&terminal, FormatterOptions::new()).unwrap();
        let text = String::from_utf8(formatter.format_alloc().unwrap().to_vec()).unwrap();
        assert_eq!(text.trim_end(), "hello\nred");
    }
}

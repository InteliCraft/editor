//! A text file as the editor holds it: normalized text plus what saving
//! needs to write the file back the way it was.
//!
//! IntelliJ keeps documents with `\n` separators and remembers the file's
//! own separator (`LoadTextUtil.detectLineSeparator`: the first separator in
//! the file), writing it back on save. A UTF-8 byte order mark is kept.

use std::path::Path;

use anyhow::{Context as _, Result, bail};

/// A line separator, as the status bar shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineSeparator {
    /// `\n`, the default for new files on Linux and macOS.
    #[default]
    Lf,
    /// `\r\n`.
    CrLf,
    /// `\r`.
    Cr,
}

impl LineSeparator {
    /// The separator's characters.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    /// The status bar label: `LF`, `CRLF`, `CR`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    /// The first separator in `text`, if any.
    pub fn detect(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let ix = bytes.iter().position(|&b| b == b'\n' || b == b'\r')?;
        Some(match (bytes[ix], bytes.get(ix + 1)) {
            (b'\r', Some(b'\n')) => Self::CrLf,
            (b'\r', _) => Self::Cr,
            _ => Self::Lf,
        })
    }
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The decoded contents of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDocument {
    text: String,
    separator: LineSeparator,
    bom: bool,
}

impl TextDocument {
    /// A new, empty document with `\n` separators.
    pub fn new(text: impl Into<String>) -> Self {
        Self::from_text(text.into(), LineSeparator::default(), false)
    }

    fn from_text(text: String, separator: LineSeparator, bom: bool) -> Self {
        Self {
            text: normalize(&text),
            separator,
            bom,
        }
    }

    /// Decodes file bytes. Only UTF-8 is supported.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (bom, body) = match bytes.strip_prefix(UTF8_BOM) {
            Some(body) => (true, body),
            None => (false, bytes),
        };
        let Ok(text) = std::str::from_utf8(body) else {
            bail!("the file is not valid UTF-8");
        };
        let separator = LineSeparator::detect(text).unwrap_or_default();
        Ok(Self::from_text(text.to_owned(), separator, bom))
    }

    /// Reads and decodes a file. Blocking: run it on a background thread.
    pub fn read(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::decode(&bytes).with_context(|| format!("cannot open {}", path.display()))
    }

    /// The text with `\n` separators.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The separator the file is written with.
    pub fn separator(&self) -> LineSeparator {
        self.separator
    }

    /// Whether the file starts with a UTF-8 byte order mark.
    pub fn has_bom(&self) -> bool {
        self.bom
    }

    /// Whether the text ends with a line separator.
    pub fn has_trailing_newline(&self) -> bool {
        self.text.ends_with('\n')
    }

    /// The same file metadata with new text, as the editor saves it.
    pub fn with_text(&self, text: impl Into<String>) -> Self {
        Self::from_text(text.into(), self.separator, self.bom)
    }

    /// Changes the separator used when writing.
    pub fn set_separator(&mut self, separator: LineSeparator) {
        self.separator = separator;
    }

    /// The bytes to write: the file's separator and byte order mark.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.text.len() + UTF8_BOM.len());
        if self.bom {
            bytes.extend_from_slice(UTF8_BOM);
        }
        match self.separator {
            LineSeparator::Lf => bytes.extend_from_slice(self.text.as_bytes()),
            separator => {
                bytes.extend_from_slice(self.text.replace('\n', separator.as_str()).as_bytes())
            }
        }
        bytes
    }

    /// Writes the file through a temporary sibling and a rename, so a failed
    /// write leaves the old contents. Blocking: run it on a background thread.
    pub fn write(&self, path: &Path) -> Result<()> {
        let file_name = path
            .file_name()
            .with_context(|| format!("{} is not a file path", path.display()))?;
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(file_name);
        temp_name.push(".intelicraft-save");
        let temp = path.with_file_name(temp_name);
        std::fs::write(&temp, self.encode())
            .with_context(|| format!("cannot write {}", temp.display()))?;
        if let Ok(metadata) = std::fs::metadata(path) {
            // Keep the file's permissions (an executable script stays one).
            let _ = std::fs::set_permissions(&temp, metadata.permissions());
        }
        std::fs::rename(&temp, path).with_context(|| format!("cannot save {}", path.display()))
    }
}

/// `\r\n` and `\r` become `\n`.
fn normalize(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_first_separator() {
        assert_eq!(
            LineSeparator::detect("a\r\nb\nc"),
            Some(LineSeparator::CrLf)
        );
        assert_eq!(LineSeparator::detect("a\nb\r\n"), Some(LineSeparator::Lf));
        assert_eq!(LineSeparator::detect("a\rb"), Some(LineSeparator::Cr));
        assert_eq!(LineSeparator::detect("abc"), None);
    }

    #[test]
    fn round_trips_separators_bom_and_trailing_newline() {
        for source in [
            "fn main() {\r\n    println!();\r\n}\r\n".as_bytes(),
            b"a\nb\nc",
            b"a\rb\r",
            b"\xEF\xBB\xBFkey = 1\r\n",
            b"",
        ] {
            let document = TextDocument::decode(source).unwrap();
            assert!(!document.text().contains('\r'));
            assert_eq!(document.encode(), source);
        }
        let document = TextDocument::decode(b"a\r\nb\r\n").unwrap();
        assert!(document.has_trailing_newline());
        assert_eq!(document.with_text("x\ny").encode(), b"x\r\ny");
    }

    #[test]
    fn rejects_invalid_utf8() {
        assert!(TextDocument::decode(&[0xFF, 0xFE, 0x00]).is_err());
    }
}

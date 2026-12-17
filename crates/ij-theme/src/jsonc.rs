//! JSON-with-comments support for IntelliJ `*.theme.json` files.

/// Replaces `//` and `/* */` comments outside string literals with spaces.
///
/// Newlines are kept, so byte offsets and line numbers reported by the JSON
/// parser still point into the original source.
pub(crate) fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        match bytes[ix] {
            b'"' => {
                out.push(b'"');
                ix += 1;
                while ix < bytes.len() {
                    let byte = bytes[ix];
                    out.push(byte);
                    ix += 1;
                    if byte == b'\\' && ix < bytes.len() {
                        out.push(bytes[ix]);
                        ix += 1;
                    } else if byte == b'"' {
                        break;
                    }
                }
            }
            b'/' if bytes.get(ix + 1) == Some(&b'/') => {
                while ix < bytes.len() && bytes[ix] != b'\n' {
                    out.push(b' ');
                    ix += 1;
                }
            }
            b'/' if bytes.get(ix + 1) == Some(&b'*') => {
                out.extend_from_slice(b"  ");
                ix += 2;
                while ix < bytes.len() {
                    if bytes[ix] == b'*' && bytes.get(ix + 1) == Some(&b'/') {
                        out.extend_from_slice(b"  ");
                        ix += 2;
                        break;
                    }
                    out.push(if bytes[ix] == b'\n' { b'\n' } else { b' ' });
                    ix += 1;
                }
            }
            byte => {
                out.push(byte);
                ix += 1;
            }
        }
    }
    // Only ASCII bytes inside comments were replaced, and multi-byte
    // sequences inside comments were replaced byte-for-byte with spaces, so
    // the result is valid UTF-8.
    String::from_utf8(out).expect("comment stripping preserves UTF-8")
}

#[cfg(test)]
mod tests {
    use super::strip_comments;

    #[test]
    fn strips_line_and_block_comments_outside_strings() {
        let source = "{\n  // note\n  \"a\": \"x // y /* z */\", /* gone\n more */ \"b\": 1\n}";
        let stripped = strip_comments(source);
        let value: serde_json::Value = serde_json::from_str(&stripped).unwrap();
        assert_eq!(value["a"], "x // y /* z */");
        assert_eq!(value["b"], 1);
        assert_eq!(stripped.lines().count(), source.lines().count());
    }

    #[test]
    fn keeps_escaped_quotes_inside_strings() {
        let source = r#"{"a": "q\"// not a comment"}"#;
        let value: serde_json::Value = serde_json::from_str(&strip_comments(source)).unwrap();
        assert_eq!(value["a"], "q\"// not a comment");
    }

    #[test]
    fn keeps_non_ascii_text() {
        let source = "{\"a\": \"é\"} // ü";
        let value: serde_json::Value = serde_json::from_str(&strip_comments(source)).unwrap();
        assert_eq!(value["a"], "é");
    }
}

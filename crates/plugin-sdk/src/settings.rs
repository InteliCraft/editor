//! Plugin-scoped persistent settings. Values are JSON text.
//!
//! Settings the user edits are declared in `plugin.toml` (API 0.2); the IDE
//! shows them as a form on Settings › Tools › <plugin name>, and [`get`]
//! returns the declared default until the user changes one:
//!
//! ```toml
//! [settings.greeting]
//! type = "string"            # "bool", "string", "enum" or "number"
//! label = "Greeting:"
//! description = "Shown by Hello: Greet."
//! default = "Hello"
//! ```
//!
//! Changes made on the Settings page arrive in
//! [`Plugin::on_settings_changed`](crate::Plugin::on_settings_changed).

use crate::HostResult;
use crate::bindings::intelicraft::plugin::settings as host;

/// The JSON value stored under `key`, else the default declared for it.
pub fn get(key: &str) -> Option<String> {
    host::get(key)
}

/// Stores a JSON value under `key`. A key declared in `[settings]` only
/// takes values that fit its declaration.
pub fn set(key: &str, json: &str) -> HostResult<()> {
    host::set(key, json)
}

/// Removes `key`.
pub fn remove(key: &str) {
    host::remove(key);
}

/// Every key that has a value, sorted.
pub fn keys() -> Vec<String> {
    host::keys()
}

/// A `bool` setting.
pub fn get_bool(key: &str) -> Option<bool> {
    get(key).and_then(|json| json.trim().parse().ok())
}

/// A `number` setting.
pub fn get_number(key: &str) -> Option<f64> {
    get(key).and_then(|json| json.trim().parse().ok())
}

/// A `string` or `enum` setting.
pub fn get_string(key: &str) -> Option<String> {
    get(key).and_then(|json| parse_json_string(&json))
}

/// Stores a `bool`.
pub fn set_bool(key: &str, value: bool) -> HostResult<()> {
    set(key, if value { "true" } else { "false" })
}

/// Stores a `string` or `enum` value.
pub fn set_string(key: &str, value: &str) -> HostResult<()> {
    set(key, &json_string(value))
}

/// Parses a JSON string literal (the SDK carries no JSON library).
pub fn parse_json_string(json: &str) -> Option<String> {
    let inner = json.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'u' => {
                let code: String = chars.by_ref().take(4).collect();
                let unit = u32::from_str_radix(&code, 16).ok()?;
                out.push(char::from_u32(unit).unwrap_or('\u{fffd}'));
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// `value` as a JSON string literal.
pub fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings_round_trip() {
        for text in [
            "",
            "plain",
            "quote \" and \\ slash",
            "line\nbreak\ttab",
            "\u{1}",
        ] {
            assert_eq!(parse_json_string(&json_string(text)).as_deref(), Some(text));
        }
        assert_eq!(parse_json_string("\"\\u00e9\"").as_deref(), Some("\u{e9}"));
        assert_eq!(parse_json_string("1"), None);
    }
}

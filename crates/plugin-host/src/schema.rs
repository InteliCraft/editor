//! The `[settings]` table of `plugin.toml` (API 0.2): the plugin settings the
//! user edits on Settings › Tools › <plugin name>.
//!
//! ```toml
//! [settings.greeting]
//! type = "string"
//! label = "Greeting:"
//! description = "Shown by Hello: Greet."
//! default = "Hello"
//!
//! [settings.loud]
//! type = "bool"
//! label = "Shout the greeting"
//! default = false
//!
//! [settings.style]
//! type = "enum"
//! label = "Style:"
//! options = ["plain", { value = "fancy", label = "Fancy" }]
//! default = "plain"
//!
//! [settings.repeat]
//! type = "number"
//! label = "Repeat:"
//! min = 1
//! max = 5
//! default = 1
//! ```
//!
//! Fields appear in the order the manifest lists them. Values are stored as
//! JSON under the field's key in the plugin's settings.

use std::{collections::BTreeMap, fmt};

use serde::Deserialize;
use serde_json::Value;

/// Longest settings key.
const MAX_KEY_LEN: usize = 64;
/// Most fields one schema may declare.
pub const MAX_SETTINGS_FIELDS: usize = 64;

/// A validated `[settings]` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsSchema {
    fields: Vec<SettingField>,
}

impl SettingsSchema {
    /// The fields, in manifest order.
    pub fn fields(&self) -> &[SettingField] {
        &self.fields
    }

    /// The field stored under `key`.
    pub fn field(&self, key: &str) -> Option<&SettingField> {
        self.fields.iter().find(|field| field.key == key)
    }

    /// Whether the schema declares no field.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Every field's default, by key.
    pub fn defaults(&self) -> BTreeMap<String, Value> {
        self.fields
            .iter()
            .map(|field| (field.key.clone(), field.default.clone()))
            .collect()
    }
}

/// One setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingField {
    key: String,
    label: String,
    description: Option<String>,
    kind: SettingKind,
    default: Value,
}

impl SettingField {
    /// The key the value is stored under.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The text next to the control.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// A comment under the control.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The type and its constraints.
    pub fn kind(&self) -> &SettingKind {
        &self.kind
    }

    /// The value when the user has not set one.
    pub fn default_value(&self) -> &Value {
        &self.default
    }

    /// Checks that `value` fits the field.
    pub fn check(&self, value: &Value) -> Result<(), String> {
        let key = &self.key;
        match (&self.kind, value) {
            (SettingKind::Bool, Value::Bool(_)) | (SettingKind::String, Value::String(_)) => Ok(()),
            (SettingKind::Enum { options }, Value::String(text)) => {
                if options.iter().any(|option| option.value == *text) {
                    Ok(())
                } else {
                    Err(format!("`{text}` is not an option of the setting `{key}`"))
                }
            }
            (SettingKind::Number { min, max, integer }, Value::Number(number)) => {
                let Some(number) = number.as_f64() else {
                    return Err(format!("the setting `{key}` needs a number"));
                };
                if *integer && number.fract() != 0.0 {
                    return Err(format!("the setting `{key}` needs a whole number"));
                }
                if min.is_some_and(|min| number < min) || max.is_some_and(|max| number > max) {
                    return Err(format!(
                        "{number} is outside the range of the setting `{key}`"
                    ));
                }
                Ok(())
            }
            (kind, _) => Err(format!("the setting `{key}` needs {}", kind.describe())),
        }
    }
}

/// The type of a setting.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    /// A check box.
    Bool,
    /// A text field.
    String,
    /// A combo box of fixed options.
    Enum {
        /// The options, in manifest order.
        options: Vec<EnumOption>,
    },
    /// A number field.
    Number {
        /// Smallest allowed value.
        min: Option<f64>,
        /// Largest allowed value.
        max: Option<f64>,
        /// Only whole numbers: the default, `min` and `max` were all
        /// written as TOML integers.
        integer: bool,
    },
}

// `min` and `max` are finite: TOML has no NaN literal that validation lets
// through, so equality is total.
impl Eq for SettingKind {}

impl SettingKind {
    fn describe(&self) -> &'static str {
        match self {
            Self::Bool => "true or false",
            Self::String => "a string",
            Self::Enum { .. } => "one of its options",
            Self::Number { .. } => "a number",
        }
    }
}

/// One option of an enum setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumOption {
    value: String,
    label: String,
}

impl EnumOption {
    /// The stored value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// The text shown; the value unless the manifest gave a label.
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// Why a `[settings]` table was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    key: String,
    message: String,
}

impl SchemaError {
    fn new(key: &str, message: impl Into<String>) -> Self {
        Self {
            key: key.to_owned(),
            message: message.into(),
        }
    }

    /// The field at fault; empty when the table as a whole is.
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.key.is_empty() {
            write!(f, "invalid [settings]: {}", self.message)
        } else {
            write!(f, "invalid setting `{}`: {}", self.key, self.message)
        }
    }
}

impl std::error::Error for SchemaError {}

/// A field as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawField {
    #[serde(rename = "type")]
    kind: RawKind,
    label: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    default: Option<toml::Value>,
    #[serde(default)]
    options: Option<Vec<RawOption>>,
    #[serde(default)]
    min: Option<toml::Value>,
    #[serde(default)]
    max: Option<toml::Value>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawKind {
    Bool,
    String,
    Enum,
    Number,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawOption {
    Value(String),
    Labeled {
        value: String,
        #[serde(default)]
        label: Option<String>,
    },
}

/// The fields as written, keyed by name, each with its position in the file.
pub(crate) type RawSchema = BTreeMap<String, toml::Spanned<RawField>>;

fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_LEN
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        && key.starts_with(|c: char| c.is_ascii_lowercase())
}

/// A TOML number as `f64`, and whether it was an integer.
fn number(key: &str, what: &str, value: &toml::Value) -> Result<(f64, bool), SchemaError> {
    match value {
        toml::Value::Integer(number) => Ok((*number as f64, true)),
        toml::Value::Float(number) if number.is_finite() => Ok((*number, false)),
        _ => Err(SchemaError::new(key, format!("`{what}` must be a number"))),
    }
}

pub(crate) fn validate(raw: RawSchema) -> Result<SettingsSchema, SchemaError> {
    if raw.len() > MAX_SETTINGS_FIELDS {
        return Err(SchemaError::new(
            "",
            format!("at most {MAX_SETTINGS_FIELDS} settings are allowed"),
        ));
    }
    let mut ordered: Vec<(String, toml::Spanned<RawField>)> = raw.into_iter().collect();
    ordered.sort_by_key(|(_, field)| field.span().start);
    let fields = ordered
        .into_iter()
        .map(|(key, field)| validate_field(key, field.into_inner()))
        .collect::<Result<_, _>>()?;
    Ok(SettingsSchema { fields })
}

fn validate_field(key: String, raw: RawField) -> Result<SettingField, SchemaError> {
    if !is_valid_key(&key) {
        return Err(SchemaError::new(
            &key,
            format!(
                "use 1 to {MAX_KEY_LEN} lowercase letters, digits, `-`, `_` or `.`, starting with a letter"
            ),
        ));
    }
    let label = raw.label.trim().to_owned();
    if label.is_empty() {
        return Err(SchemaError::new(&key, "the label is empty"));
    }
    let only_for = |present: bool, what: &str, kinds: &str| {
        if present {
            Err(SchemaError::new(
                &key,
                format!("`{what}` applies only to {kinds} settings"),
            ))
        } else {
            Ok(())
        }
    };
    let is_number = matches!(raw.kind, RawKind::Number);
    only_for(!is_number && raw.min.is_some(), "min", "number")?;
    only_for(!is_number && raw.max.is_some(), "max", "number")?;
    only_for(
        !matches!(raw.kind, RawKind::Enum) && raw.options.is_some(),
        "options",
        "enum",
    )?;

    let wrong_default = |kind: &str| SchemaError::new(&key, format!("the default must be {kind}"));
    let (kind, default) = match raw.kind {
        RawKind::Bool => match raw.default {
            None => (SettingKind::Bool, Value::Bool(false)),
            Some(toml::Value::Boolean(value)) => (SettingKind::Bool, Value::Bool(value)),
            Some(_) => return Err(wrong_default("true or false")),
        },
        RawKind::String => match raw.default {
            None => (SettingKind::String, Value::String(String::new())),
            Some(toml::Value::String(value)) => (SettingKind::String, Value::String(value)),
            Some(_) => return Err(wrong_default("a string")),
        },
        RawKind::Enum => {
            let options: Vec<EnumOption> = raw
                .options
                .unwrap_or_default()
                .into_iter()
                .map(|option| match option {
                    RawOption::Value(value) => EnumOption {
                        label: value.clone(),
                        value,
                    },
                    RawOption::Labeled { value, label } => EnumOption {
                        label: label.unwrap_or_else(|| value.clone()),
                        value,
                    },
                })
                .collect();
            if options.is_empty() {
                return Err(SchemaError::new(&key, "an enum setting needs `options`"));
            }
            for (index, option) in options.iter().enumerate() {
                if option.value.is_empty() {
                    return Err(SchemaError::new(&key, "an option value is empty"));
                }
                if options[..index]
                    .iter()
                    .any(|seen| seen.value == option.value)
                {
                    return Err(SchemaError::new(
                        &key,
                        format!("the option `{}` is listed twice", option.value),
                    ));
                }
            }
            let default = match raw.default {
                None => options[0].value.clone(),
                Some(toml::Value::String(value)) => {
                    if !options.iter().any(|option| option.value == value) {
                        return Err(SchemaError::new(
                            &key,
                            format!("the default `{value}` is not one of the options"),
                        ));
                    }
                    value
                }
                Some(_) => return Err(wrong_default("one of the options")),
            };
            (SettingKind::Enum { options }, Value::String(default))
        }
        RawKind::Number => {
            let min = raw
                .min
                .as_ref()
                .map(|v| number(&key, "min", v))
                .transpose()?;
            let max = raw
                .max
                .as_ref()
                .map(|v| number(&key, "max", v))
                .transpose()?;
            if let (Some((min, _)), Some((max, _))) = (min, max)
                && min > max
            {
                return Err(SchemaError::new(&key, "`min` is greater than `max`"));
            }
            let default = match &raw.default {
                Some(value) => {
                    number(&key, "default", value).map_err(|_| wrong_default("a number"))?
                }
                None => {
                    let fallback = min.map_or(0.0, |(min, _)| min).max(0.0);
                    let fallback = max.map_or(fallback, |(max, _)| fallback.min(max));
                    (fallback, true)
                }
            };
            let integer = [Some(default), min, max]
                .into_iter()
                .flatten()
                .all(|(_, integer)| integer);
            let (default, _) = default;
            if min.is_some_and(|(min, _)| default < min)
                || max.is_some_and(|(max, _)| default > max)
            {
                return Err(SchemaError::new(
                    &key,
                    "the default is outside `min`..`max`",
                ));
            }
            let json = if integer {
                Value::from(default as i64)
            } else {
                serde_json::Number::from_f64(default)
                    .map(Value::Number)
                    .ok_or_else(|| wrong_default("a finite number"))?
            };
            (
                SettingKind::Number {
                    min: min.map(|(min, _)| min),
                    max: max.map(|(max, _)| max),
                    integer,
                },
                json,
            )
        }
    };

    Ok(SettingField {
        key,
        label,
        description: raw
            .description
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty()),
        kind,
        default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Deserialize)]
    struct Wrapper {
        settings: RawSchema,
    }

    fn parse(text: &str) -> Result<SettingsSchema, SchemaError> {
        let wrapper: Wrapper = toml::from_str(text)
            .map_err(|error| SchemaError::new("", format!("syntax: {}", error.message())))?;
        validate(wrapper.settings)
    }

    #[test]
    fn parses_every_kind_in_manifest_order() {
        let schema = parse(
            r#"
            [settings.zeta]
            type = "string"
            label = "Greeting:"
            description = "  Shown on Greet. "
            default = "Hello"

            [settings.alpha]
            type = "bool"
            label = "Loud"

            [settings.style]
            type = "enum"
            label = "Style:"
            options = ["plain", { value = "fancy", label = "Fancy" }]

            [settings.repeat]
            type = "number"
            label = "Repeat:"
            min = 1
            max = 5
            default = 2

            [settings.ratio]
            type = "number"
            label = "Ratio:"
            default = 0.5
            "#,
        )
        .unwrap();
        let keys: Vec<_> = schema.fields().iter().map(SettingField::key).collect();
        assert_eq!(keys, ["zeta", "alpha", "style", "repeat", "ratio"]);
        let zeta = schema.field("zeta").unwrap();
        assert_eq!(zeta.description(), Some("Shown on Greet."));
        assert_eq!(zeta.default_value(), &json!("Hello"));
        assert_eq!(
            schema.field("alpha").unwrap().default_value(),
            &json!(false)
        );
        let style = schema.field("style").unwrap();
        assert_eq!(style.default_value(), &json!("plain"));
        let SettingKind::Enum { options } = style.kind() else {
            panic!("not an enum")
        };
        assert_eq!(options[1].label(), "Fancy");
        let repeat = schema.field("repeat").unwrap();
        assert_eq!(repeat.default_value(), &json!(2));
        assert!(matches!(
            repeat.kind(),
            SettingKind::Number { integer: true, .. }
        ));
        assert!(matches!(
            schema.field("ratio").unwrap().kind(),
            SettingKind::Number { integer: false, .. }
        ));
        assert_eq!(schema.defaults().len(), 5);
    }

    #[test]
    fn checks_values_against_the_field() {
        let schema = parse(
            r#"
            [settings.style]
            type = "enum"
            label = "Style:"
            options = ["plain", "fancy"]
            [settings.repeat]
            type = "number"
            label = "Repeat:"
            min = 1
            max = 5
            [settings.on]
            type = "bool"
            label = "On"
            "#,
        )
        .unwrap();
        let style = schema.field("style").unwrap();
        assert!(style.check(&json!("fancy")).is_ok());
        assert!(style.check(&json!("other")).is_err());
        assert!(style.check(&json!(1)).is_err());
        let repeat = schema.field("repeat").unwrap();
        assert_eq!(repeat.default_value(), &json!(1));
        assert!(repeat.check(&json!(5)).is_ok());
        assert!(repeat.check(&json!(6)).is_err());
        assert!(repeat.check(&json!(2.5)).is_err());
        assert!(schema.field("on").unwrap().check(&json!("yes")).is_err());
    }

    #[test]
    fn rejects_malformed_fields() {
        for (bad, why) in [
            (
                "[settings.Bad]\ntype = \"bool\"\nlabel = \"x\"",
                "lowercase",
            ),
            (
                "[settings.a]\ntype = \"bool\"\nlabel = \" \"",
                "label is empty",
            ),
            (
                "[settings.a]\ntype = \"bool\"\nlabel = \"x\"\ndefault = 1",
                "true or false",
            ),
            (
                "[settings.a]\ntype = \"string\"\nlabel = \"x\"\ndefault = true",
                "a string",
            ),
            (
                "[settings.a]\ntype = \"enum\"\nlabel = \"x\"",
                "needs `options`",
            ),
            (
                "[settings.a]\ntype = \"enum\"\nlabel = \"x\"\noptions = [\"a\", \"a\"]",
                "twice",
            ),
            (
                "[settings.a]\ntype = \"enum\"\nlabel = \"x\"\noptions = [\"a\"]\ndefault = \"b\"",
                "not one of",
            ),
            (
                "[settings.a]\ntype = \"number\"\nlabel = \"x\"\nmin = 3\nmax = 1",
                "greater",
            ),
            (
                "[settings.a]\ntype = \"number\"\nlabel = \"x\"\nmax = 1\ndefault = 2",
                "outside",
            ),
            (
                "[settings.a]\ntype = \"bool\"\nlabel = \"x\"\nmin = 1",
                "applies only",
            ),
            (
                "[settings.a]\ntype = \"string\"\nlabel = \"x\"\noptions = [\"a\"]",
                "applies only",
            ),
        ] {
            let error = parse(bad).unwrap_err().to_string();
            assert!(error.contains(why), "{bad}: {error}");
        }
        for bad in [
            "[settings.a]\ntype = \"color\"\nlabel = \"x\"",
            "[settings.a]\ntype = \"bool\"\nlabel = \"x\"\nwidth = 3",
            "[settings.a]\ntype = \"bool\"",
        ] {
            assert!(
                parse(bad).unwrap_err().to_string().contains("syntax"),
                "{bad}"
            );
        }
    }
}

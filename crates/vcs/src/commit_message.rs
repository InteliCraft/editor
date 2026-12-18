//! The commit message inspections of Settings › Version Control › Commit
//! (`SubjectBodySeparationInspection`, `SubjectLimitInspection`,
//! `BodyLimitInspection`) and wrapping the body at the right margin while
//! typing (`WRAP_WHEN_TYPING_REACHES_RIGHT_MARGIN`).

use gpui_kit::{App, Global};

/// What the Commit tool window checks a message for. A GPUI global; see
/// [`set_commit_message_rules`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitMessageRules {
    /// "Blank line between subject and body".
    pub blank_line_between_subject_and_body: bool,
    /// "Limit subject line": its right margin.
    pub subject_limit: Option<usize>,
    /// "Limit body line": its right margin.
    pub body_limit: Option<usize>,
    /// "Wrap when typing reaches right margin" (the body's).
    pub wrap_body: bool,
}

impl Default for CommitMessageRules {
    fn default() -> Self {
        Self {
            blank_line_between_subject_and_body: true,
            subject_limit: Some(72),
            body_limit: Some(72),
            wrap_body: false,
        }
    }
}

impl Global for CommitMessageRules {}

impl CommitMessageRules {
    /// The rules in effect: the global, else IntelliJ's defaults.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// What is wrong with `message`, in IntelliJ's words.
    pub fn problems(&self, message: &str) -> Vec<String> {
        let mut problems = Vec::new();
        let mut lines = message.lines();
        let subject = lines.next().unwrap_or_default();
        if let Some(limit) = self.subject_limit
            && subject.chars().count() > limit
        {
            problems.push(format!("Subject cannot exceed {limit} characters"));
        }
        let second = lines.next();
        if self.blank_line_between_subject_and_body
            && second.is_some_and(|line| !line.trim().is_empty())
        {
            problems.push("Missing blank line between subject and body".to_owned());
        }
        if let Some(limit) = self.body_limit
            && second
                .into_iter()
                .chain(lines)
                .any(|line| line.chars().count() > limit)
        {
            problems.push(format!("Body lines cannot exceed {limit} characters"));
        }
        problems
    }

    /// `message` with its body lines broken at the last space before the
    /// right margin, when wrapping is on; `None` when nothing changes. A
    /// space becomes a line break, so every offset stays where it was.
    pub fn wrap(&self, message: &str) -> Option<String> {
        let limit = self.body_limit.filter(|_| self.wrap_body)?;
        let mut bytes = message.as_bytes().to_vec();
        let mut changed = false;
        let mut line_start = 0;
        for (index, line) in message.split_inclusive('\n').enumerate() {
            let body = line.trim_end_matches('\n');
            if index > 0 {
                let mut start = 0;
                // Wrap repeatedly: a long pasted line may need several breaks.
                loop {
                    let rest = &body[start..];
                    if rest.chars().count() <= limit {
                        break;
                    }
                    let cut = rest
                        .char_indices()
                        .nth(limit)
                        .map_or(rest.len(), |(at, _)| at);
                    let Some(space) = rest[..=cut.min(rest.len() - 1)].rfind(' ') else {
                        break;
                    };
                    if space == 0 {
                        break;
                    }
                    bytes[line_start + start + space] = b'\n';
                    changed = true;
                    start += space + 1;
                }
            }
            line_start += line.len();
        }
        changed.then(|| String::from_utf8(bytes).unwrap_or_else(|_| message.to_owned()))
    }
}

/// Sets the commit message rules.
pub fn set_commit_message_rules(rules: CommitMessageRules, cx: &mut App) {
    if cx.try_global::<CommitMessageRules>() != Some(&rules) {
        cx.set_global(rules);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_problems_intellij_reports() {
        let rules = CommitMessageRules {
            subject_limit: Some(10),
            body_limit: Some(12),
            ..CommitMessageRules::default()
        };
        assert!(rules.problems("Fix it\n\nShort body").is_empty());
        assert_eq!(
            rules.problems("A long subject line\nNo blank line here at all"),
            [
                "Subject cannot exceed 10 characters",
                "Missing blank line between subject and body",
                "Body lines cannot exceed 12 characters",
            ]
        );
        let lenient = CommitMessageRules {
            blank_line_between_subject_and_body: false,
            subject_limit: None,
            body_limit: None,
            wrap_body: false,
        };
        assert!(lenient.problems("A long subject line\nbody").is_empty());
    }

    #[test]
    fn wraps_body_lines_at_the_margin() {
        let rules = CommitMessageRules {
            body_limit: Some(10),
            wrap_body: true,
            ..CommitMessageRules::default()
        };
        assert_eq!(
            rules
                .wrap("A subject that is long\n\none two three four")
                .as_deref(),
            Some("A subject that is long\n\none two\nthree four")
        );
        assert_eq!(rules.wrap("Subject\n\nshort"), None);
        let off = CommitMessageRules {
            wrap_body: false,
            ..rules
        };
        assert_eq!(off.wrap("S\n\none two three four"), None);
    }
}

//! The generated project avatar: IntelliJ's colored square with initials
//! (`AvatarUtils`, `RecentProjectIconHelper`).

/// The number of entries in the project color palette
/// (`ProjectIconPalette.gradients`).
pub const PROJECT_COLOR_COUNT: usize = 9;

/// The initials of a project avatar, as `AvatarUtils.initials` computes
/// them: the capitals of a camel-case name (`MyProject` → `MP`), else the
/// first letters of the first and last words split by space, comma, dash,
/// underscore or dot (`my-cool_app` → `MA`), else the first letter.
pub fn initials(name: &str) -> String {
    let filtered = name.trim();
    let camel = camel_case_initials(name);
    if camel.chars().count() == 2 {
        return camel;
    }
    const DELIMITERS: &[&[char]] = &[&[' '], &[','], &['-'], &['_'], &['.'], &['`', '\'', '"']];
    let words = DELIMITERS.iter().find_map(|delimiters| {
        let words: Vec<String> = filtered
            .split(*delimiters)
            .map(|word| word.chars().filter(|c| c.is_alphanumeric()).collect())
            .filter(|word: &String| !word.is_empty())
            .collect();
        (words.len() >= 2).then_some(words)
    });
    match words {
        Some(words) => [words.first(), words.last()]
            .into_iter()
            .flatten()
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .to_uppercase(),
        None => camel,
    }
}

fn camel_case_initials(text: &str) -> String {
    text.chars()
        .skip_while(|c| !c.is_alphabetic())
        .take_while(|c| c.is_alphanumeric())
        .enumerate()
        .filter(|(ix, c)| *ix == 0 || c.is_uppercase())
        .map(|(_, c)| c)
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// Java's `String.hashCode` over UTF-16 code units, which IntelliJ uses to
/// pick a palette entry, so a project gets the same color as there.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit as i32)
    })
}

/// The palette entry of a project at `path`: `abs(path.hashCode() % 9)`
/// (`getGeneratedNonLocalProjectIcon`).
pub fn color_index(path: &str) -> usize {
    (java_hash(path) % PROJECT_COLOR_COUNT as i32).unsigned_abs() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_follow_avatar_utils() {
        assert_eq!(initials("MyProject"), "MP");
        assert_eq!(initials("intelicraft"), "I");
        assert_eq!(initials("my-cool_app"), "MC");
        assert_eq!(initials("rust analyzer"), "RA");
        assert_eq!(initials("spring_boot_demo"), "SD");
    }

    #[test]
    fn color_index_matches_java_hash() {
        // "abc".hashCode() == 96354; 96354 % 9 == 0.
        assert_eq!(java_hash("abc"), 96354);
        assert_eq!(color_index("abc"), 0);
        assert!(color_index("/home/user/projects/intelicraft") < PROJECT_COLOR_COUNT);
    }
}

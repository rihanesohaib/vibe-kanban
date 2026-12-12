use regex::Regex;
use uuid::Uuid;

pub fn git_branch_id(input: &str) -> String {
    // 1. lowercase
    let lower = input.to_lowercase();

    // 2. replace non-alphanumerics with hyphens
    let re = Regex::new(r"[^a-z0-9]+").unwrap();
    let slug = re.replace_all(&lower, "-");

    // 3. trim extra hyphens
    let trimmed = slug.trim_matches('-');

    // 4. take up to 16 chars, then trim trailing hyphens again
    let cut: String = trimmed.chars().take(16).collect();
    cut.trim_end_matches('-').to_string()
}

pub fn short_uuid(u: &Uuid) -> String {
    // to_simple() gives you a 32-char hex string with no hyphens
    let full = u.simple().to_string();
    full.chars().take(4).collect() // grab the first 4 chars
}

pub fn truncate_to_char_boundary(content: &str, max_len: usize) -> &str {
    if content.len() <= max_len {
        return content;
    }

    let cutoff = content
        .char_indices()
        .map(|(idx, _)| idx)
        .chain(std::iter::once(content.len()))
        .take_while(|&idx| idx <= max_len)
        .last()
        .unwrap_or(0);

    debug_assert!(content.is_char_boundary(cutoff));
    &content[..cutoff]
}

#[cfg(test)]
mod tests {

    #[test]
    fn test_truncate_to_char_boundary() {
        use super::truncate_to_char_boundary;

        let input = "a".repeat(10);
        assert_eq!(truncate_to_char_boundary(&input, 7), "a".repeat(7));

        let input = "hello world";
        assert_eq!(truncate_to_char_boundary(input, input.len()), input);

        let input = "🔥🔥🔥"; // each fire emoji is 4 bytes
        assert_eq!(truncate_to_char_boundary(input, 5), "🔥");
        assert_eq!(truncate_to_char_boundary(input, 3), "");
    }

    #[test]
    fn git_branch_id_drops_empty_and_punctuation_only_titles() {
        use super::git_branch_id;

        // An empty slug becomes a trailing hyphen on `{short_uuid}-{slug}`.
        assert_eq!(git_branch_id(""), "");
        assert_eq!(git_branch_id("   "), "");
        assert_eq!(git_branch_id("!!!"), "");
        assert_eq!(git_branch_id("---"), "");
        assert_eq!(git_branch_id("🎉"), "");
    }

    #[test]
    fn git_branch_id_lowercases_and_collapses_separators() {
        use super::git_branch_id;

        assert_eq!(git_branch_id("Hello World"), "hello-world");
        assert_eq!(git_branch_id("--Hello--"), "hello");
        assert_eq!(git_branch_id("Hello---World!!!"), "hello-world");
        assert_eq!(git_branch_id("v1.2_3"), "v1-2-3");
        // A slash would add a path segment under `{prefix}/{uuid}-`.
        assert_eq!(git_branch_id("foo/bar"), "foo-bar");
        assert_eq!(git_branch_id("../etc"), "etc");
        // CamelCase is not split. Only non-alphanumerics become hyphens.
        assert_eq!(git_branch_id("FixBug"), "fixbug");
    }

    #[test]
    fn git_branch_id_cuts_at_16_chars_and_drops_a_trailing_hyphen() {
        use super::git_branch_id;

        assert_eq!(git_branch_id("abcdefghijklmnop"), "abcdefghijklmnop");
        assert_eq!(git_branch_id("abcdefghijklmnopq"), "abcdefghijklmnop");
        // The 16th character is the hyphen that replaced the space.
        assert_eq!(git_branch_id("abcdefghijklmno extra"), "abcdefghijklmno");
    }

    #[test]
    fn git_branch_id_treats_non_ascii_as_a_separator() {
        use super::git_branch_id;

        assert_eq!(git_branch_id("Café Menu"), "caf-menu");
        assert_eq!(git_branch_id("Fix 🔥 now"), "fix-now");
        assert_eq!(git_branch_id("🔥 Fix"), "fix");
        // 'İ' lowercases to 'i' plus a combining dot, and 'ß' is not [a-z0-9].
        assert_eq!(git_branch_id("İstanbul"), "i-stanbul");
        assert_eq!(git_branch_id("Straße"), "stra-e");
    }
}

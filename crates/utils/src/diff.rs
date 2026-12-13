use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use similar::TextDiff;
use ts_rs::TS;
use uuid::Uuid;

// Structs compatible with props: https://github.com/MrWangJustToDo/git-diff-view

// Worktree diffs for the diffs tab: minimal, no hunks, optional full contents
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub change: DiffChangeKind,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub old_content: Option<String>,
    pub new_content: Option<String>,
    /// True when file contents are intentionally omitted (e.g., too large)
    pub content_omitted: bool,
    /// Optional precomputed stats for omitted content
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
    pub repo_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DiffChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    PermissionChange,
}

// ==============================
// Unified diff utility functions
// ==============================

/// Converts a replace diff to a list of unified diff hunks.
/// Uses a context limit of 3 lines.
fn create_unified_diff_hunks(old: &str, new: &str) -> Vec<String> {
    let old = ensure_newline(old);
    let new = ensure_newline(new);

    let diff = TextDiff::from_lines(&old, &new);

    // Generate unified diff with context
    let unified_diff = diff
        .unified_diff()
        .context_radius(3)
        .header("a", "b")
        .to_string();

    extract_unified_diff_hunks(&unified_diff)
}

/// Creates a full unified diff with the file path in the header.
pub fn create_unified_diff(file_path: &str, old: &str, new: &str) -> String {
    let hunks = create_unified_diff_hunks(old, new);
    concatenate_diff_hunks(file_path, &hunks)
}

// ensure a line ends with a newline character
fn ensure_newline(line: &str) -> Cow<'_, str> {
    if line.ends_with('\n') {
        Cow::Borrowed(line)
    } else {
        let mut owned = line.to_owned();
        owned.push('\n');
        Cow::Owned(owned)
    }
}

/// Extracts unified diff hunks from a string containing a full unified diff.
/// Tolerates non-diff lines and missing `@@`` hunk headers.
pub fn extract_unified_diff_hunks(unified_diff: &str) -> Vec<String> {
    let lines = unified_diff.split_inclusive('\n').collect::<Vec<_>>();

    if !lines.iter().any(|l| l.starts_with("@@")) {
        // No @@ hunk headers: treat as a single hunk
        let hunk = lines
            .iter()
            .copied()
            .filter(|line| line.starts_with([' ', '+', '-']))
            .collect::<String>();

        let old_count = lines
            .iter()
            .filter(|line| line.starts_with(['-', ' ']))
            .count();
        let new_count = lines
            .iter()
            .filter(|line| line.starts_with(['+', ' ']))
            .count();

        return if hunk.is_empty() {
            vec![]
        } else {
            vec![format!("@@ -1,{old_count} +1,{new_count} @@\n{hunk}")]
        };
    }

    let mut hunks = vec![];
    let mut current_hunk: Option<String> = None;

    // Collect hunks starting with @@ headers
    for line in lines {
        if line.starts_with("@@") {
            // new hunk starts
            if let Some(hunk) = current_hunk.take() {
                // flush current hunk
                if !hunk.is_empty() {
                    hunks.push(hunk);
                }
            }
            current_hunk = Some(line.to_string());
        } else if let Some(ref mut hunk) = current_hunk {
            if line.starts_with([' ', '+', '-']) {
                // hunk content
                hunk.push_str(line);
            } else {
                // unknown line, flush current hunk
                if !hunk.is_empty() {
                    hunks.push(hunk.clone());
                }
                current_hunk = None;
            }
        }
    }
    // we have reached the end. flush the last hunk if it exists
    if let Some(hunk) = current_hunk
        && !hunk.is_empty()
    {
        hunks.push(hunk);
    }

    // Fix hunk headers if they are empty @@\n
    hunks = fix_hunk_headers(hunks);

    hunks
}

// Helper function to ensure valid hunk headers
fn fix_hunk_headers(hunks: Vec<String>) -> Vec<String> {
    if hunks.is_empty() {
        return hunks;
    }

    let mut new_hunks = Vec::new();
    // if hunk header is empty @@\n, ten we need to replace it with a valid header
    for hunk in hunks {
        let mut lines = hunk
            .split_inclusive('\n')
            .map(str::to_string)
            .collect::<Vec<_>>();
        if lines.len() < 2 {
            // empty hunk, skip
            continue;
        }

        let header = &lines[0];
        if !header.starts_with("@@") {
            // no header, skip
            continue;
        }

        if header.trim() == "@@" {
            // empty header, replace with a valid one
            lines.remove(0);
            let old_count = lines
                .iter()
                .filter(|line| line.starts_with(['-', ' ']))
                .count();
            let new_count = lines
                .iter()
                .filter(|line| line.starts_with(['+', ' ']))
                .count();
            let new_header = format!("@@ -1,{old_count} +1,{new_count} @@");
            lines.insert(0, new_header);
            new_hunks.push(lines.join(""));
        } else {
            // valid header, keep as is
            new_hunks.push(hunk);
        }
    }

    new_hunks
}

/// Creates a full unified diff with the file path in the header.
///
/// Outputs git-diff format (`diff --git` prefix) so that downstream parsers
/// (e.g. @pierre/diffs) split on `^diff --git` boundaries instead of
/// `^---\s+\S`, which collides with deleted lines starting with `-- `.
pub fn concatenate_diff_hunks(file_path: &str, hunks: &[String]) -> String {
    let mut unified_diff = String::new();

    let header =
        format!("diff --git a/{file_path} b/{file_path}\n--- a/{file_path}\n+++ b/{file_path}\n");

    unified_diff.push_str(&header);

    if !hunks.is_empty() {
        let lines = hunks
            .iter()
            .flat_map(|hunk| hunk.lines())
            .filter(|line| line.starts_with("@@ ") || line.starts_with([' ', '+', '-']))
            .collect::<Vec<_>>();
        unified_diff.push_str(lines.join("\n").as_str());
        if !unified_diff.ends_with('\n') {
            unified_diff.push('\n');
        }
    }

    unified_diff
}

/// Normalizes a unified diff the format supported by the diff viewer,
pub fn normalize_unified_diff(file_path: &str, unified_diff: &str) -> String {
    let hunks = extract_unified_diff_hunks(unified_diff);
    concatenate_diff_hunks(file_path, &hunks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_missing_hunk_header_counts_only_diff_lines() {
        // No @@ header: one hunk is invented, and prose is neither body nor a count.
        assert_eq!(
            extract_unified_diff_hunks("note\n alpha\n-beta\n+gamma\n"),
            vec!["@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n"]
        );
        assert!(extract_unified_diff_hunks("").is_empty());
        assert!(extract_unified_diff_hunks("\n\n").is_empty());
        assert!(extract_unified_diff_hunks("note\n").is_empty());
    }

    #[test]
    fn test_non_diff_line_ends_the_hunk_and_a_header_alone_is_dropped() {
        assert!(extract_unified_diff_hunks("@@ -1,1 +1,1 @@\n").is_empty());

        // `---` / `+++` before the first header are file headers, not deletions.
        // A later non-diff line ends the hunk, so `+orphan` is not attached.
        let raw = concat!(
            "--- a/other.rs\n",
            "+++ b/other.rs\n",
            "@@ -1,1 +1,1 @@\n",
            " kept\n",
            "not a diff line\n",
            "+orphan\n",
            "@@ -4,1 +4,1 @@\n",
            "-tail\n",
        );
        assert_eq!(
            extract_unified_diff_hunks(raw),
            vec!["@@ -1,1 +1,1 @@\n kept\n", "@@ -4,1 +4,1 @@\n-tail\n"]
        );
    }

    #[test]
    fn test_empty_hunk_header_is_rewritten_and_a_real_header_is_not() {
        let hunks = extract_unified_diff_hunks("@@\n stay\n-old\n+new\n");
        assert_eq!(hunks.len(), 1);
        let hunk = &hunks[0];
        assert!(
            hunk.starts_with("@@ -1,2 +1,2 @@"),
            "empty header was not rewritten with counts: {hunk}"
        );
        assert!(hunk.contains(" stay\n"), "{hunk}");
        assert!(hunk.contains("-old\n"), "{hunk}");
        assert!(hunk.contains("+new\n"), "{hunk}");

        // Line numbers come from the file, so a populated header must survive
        // even when a recount of the body would disagree.
        let original = "@@ -40,1 +40,2 @@\n+inserted\n";
        assert_eq!(
            extract_unified_diff_hunks(original),
            vec![original.to_string()]
        );
    }

    #[test]
    fn test_concatenate_emits_one_git_header_and_keeps_deleted_dash_lines() {
        assert_eq!(
            concatenate_diff_hunks("src/app.rs", &[]),
            "diff --git a/src/app.rs b/src/app.rs\n--- a/src/app.rs\n+++ b/src/app.rs\n"
        );

        let hunks = vec![
            concat!(
                "@@ -1,2 +1,2 @@\n",
                " keep\n",
                "-old\n",
                "+new\n",
                "\\ No newline at end of file\n",
            )
            .to_string(),
            concat!(
                "diff --git a/evil b/evil\n",
                "@@ -8,1 +8,1 @@\n",
                "--- removed flag\n",
                "noise\n",
            )
            .to_string(),
        ];
        let diff = concatenate_diff_hunks("src/app.rs", &hunks);
        assert_eq!(
            diff,
            concat!(
                "diff --git a/src/app.rs b/src/app.rs\n",
                "--- a/src/app.rs\n",
                "+++ b/src/app.rs\n",
                "@@ -1,2 +1,2 @@\n",
                " keep\n",
                "-old\n",
                "+new\n",
                "@@ -8,1 +8,1 @@\n",
                "--- removed flag\n",
            )
        );
        assert_eq!(diff.matches("diff --git").count(), 1);
    }

    #[test]
    fn test_normalize_uses_the_given_path_and_drops_noise() {
        let raw = concat!(
            "--- a/ignored.rs\n",
            "+++ b/ignored.rs\n",
            "@@ -1,3 +1,3 @@ fn run\n",
            " same\n",
            "-old\n",
            "+new\n",
            "index 111..222 100644\n",
            "@@ -20,1 +20,1 @@\n",
            "--- removed flag\n",
        );
        assert_eq!(
            normalize_unified_diff("pkg/lib.rs", raw),
            concat!(
                "diff --git a/pkg/lib.rs b/pkg/lib.rs\n",
                "--- a/pkg/lib.rs\n",
                "+++ b/pkg/lib.rs\n",
                "@@ -1,3 +1,3 @@ fn run\n",
                " same\n",
                "-old\n",
                "+new\n",
                "@@ -20,1 +20,1 @@\n",
                "--- removed flag\n",
            )
        );

        let crlf = "@@ -1,1 +1,1 @@\r\n-old\r\n+new\r\n";
        let normalized = normalize_unified_diff("src/app.rs", crlf);
        assert!(!normalized.contains('\r'));
        assert!(normalized.contains("@@ -1,1 +1,1 @@\n-old\n+new\n"));
    }

    fn numbered(changed: &[usize]) -> String {
        (1..=20)
            .map(|i| {
                if changed.contains(&i) {
                    format!("edit{i:02}\n")
                } else {
                    format!("line{i:02}\n")
                }
            })
            .collect()
    }

    #[test]
    fn test_create_unified_diff_signs_edits_and_limits_context() {
        let added = create_unified_diff("new.rs", "", "fn main() {}\n");
        assert!(added.starts_with("diff --git a/new.rs b/new.rs\n--- a/new.rs\n+++ b/new.rs\n"));
        assert!(added.contains("+fn main() {}\n"), "{added}");
        assert!(!added.contains("-fn main() {}\n"), "{added}");

        let removed = create_unified_diff("old.rs", "fn main() {}\n", "");
        assert!(removed.contains("-fn main() {}\n"), "{removed}");
        assert!(!removed.contains("+fn main() {}\n"), "{removed}");

        // A missing trailing newline is normalized away before the comparison.
        let newline_only = create_unified_diff("note.txt", "hello", "hello\n");
        assert!(!newline_only.contains("-hello"), "{newline_only}");
        assert!(!newline_only.contains("+hello"), "{newline_only}");
        assert!(newline_only.starts_with("diff --git a/note.txt b/note.txt\n"));

        // One change keeps a three-line context and does not pull in the rest of the file.
        let one = create_unified_diff("src/lib.rs", &numbered(&[]), &numbered(&[5]));
        assert!(one.contains("-line05\n"), "{one}");
        assert!(one.contains("+edit05\n"), "{one}");
        assert!(one.contains(" line02\n"), "{one}");
        assert!(one.contains(" line04\n"), "{one}");
        assert!(one.contains(" line06\n"), "{one}");
        assert!(one.contains(" line08\n"), "{one}");
        assert!(!one.contains(" line01\n"), "{one}");
        assert!(!one.contains(" line09\n"), "{one}");
        assert_eq!(one.matches("\n@@ ").count(), 1, "{one}");

        // Two edits far apart stay separate hunks, so context from one cannot hide the other.
        let two = create_unified_diff("src/lib.rs", &numbered(&[]), &numbered(&[1, 15]));
        assert!(two.contains("-line01\n"), "{two}");
        assert!(two.contains("+edit01\n"), "{two}");
        assert!(two.contains("-line15\n"), "{two}");
        assert!(two.contains("+edit15\n"), "{two}");
        assert!(two.contains(" line04\n"), "{two}");
        assert!(two.contains(" line12\n"), "{two}");
        assert!(two.contains(" line18\n"), "{two}");
        assert!(!two.contains(" line05\n"), "{two}");
        assert!(!two.contains(" line11\n"), "{two}");
        assert!(!two.contains(" line19\n"), "{two}");
        assert_eq!(two.matches("\n@@ ").count(), 2, "{two}");
    }
}

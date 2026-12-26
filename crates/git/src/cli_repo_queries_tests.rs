use std::{
    fs,
    path::{Path, PathBuf},
};

use tempfile::TempDir;

use super::*;

fn write_file(base: &Path, rel: &str, content: &str) {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn git(repo: &Path, args: &[&str]) {
    GitCli::new().git(repo, args.iter().copied()).unwrap();
}

fn init_repo(root: &TempDir) -> PathBuf {
    let repo = root.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test User"]);
    git(&repo, &["config", "user.email", "test@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    repo
}

fn init_committed_repo(root: &TempDir) -> PathBuf {
    let repo = init_repo(root);
    write_file(&repo, "tracked.txt", "base\n");
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "initial"]);
    repo
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap()
}

fn status_path(entry: &StatusEntry) -> String {
    String::from_utf8(entry.path.clone()).unwrap()
}

fn find_status<'a>(status: &'a WorktreeStatus, path: &str) -> &'a StatusEntry {
    status
        .entries
        .iter()
        .find(|entry| {
            let listed = status_path(entry);
            listed == path || listed.trim_end_matches('/') == path
        })
        .unwrap_or_else(|| panic!("missing status entry for {path}"))
}

fn remote_map(remotes: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut remotes = remotes;
    remotes.sort();
    remotes
}

#[test]
fn list_remotes_is_empty_when_none_are_configured() {
    let root = TempDir::new().unwrap();
    let repo = init_repo(&root);
    let remotes = GitCli::new().list_remotes(&repo).unwrap();
    assert!(remotes.is_empty());
}

#[test]
fn list_remotes_strips_fetch_and_push_suffixes_and_keeps_the_first_url() {
    let root = TempDir::new().unwrap();
    let repo = init_repo(&root);
    git(
        &repo,
        &["remote", "add", "origin", "https://example.com/fetch.git"],
    );
    git(
        &repo,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://example.com/push.git",
        ],
    );

    let remotes = GitCli::new().list_remotes(&repo).unwrap();
    assert_eq!(
        remotes,
        vec![(
            "origin".to_string(),
            "https://example.com/fetch.git".to_string()
        )]
    );
}

#[test]
fn list_remotes_keeps_each_remote_name_once() {
    let root = TempDir::new().unwrap();
    let repo = init_repo(&root);
    git(
        &repo,
        &["remote", "add", "origin", "https://example.com/origin.git"],
    );
    git(
        &repo,
        &[
            "remote",
            "add",
            "upstream",
            "https://example.com/upstream.git",
        ],
    );

    let remotes = remote_map(GitCli::new().list_remotes(&repo).unwrap());
    assert_eq!(
        remotes,
        vec![
            (
                "origin".to_string(),
                "https://example.com/origin.git".to_string()
            ),
            (
                "upstream".to_string(),
                "https://example.com/upstream.git".to_string()
            ),
        ]
    );
}

#[test]
fn list_worktrees_reports_the_main_checkout_and_branch() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    let entries = GitCli::new().list_worktrees(&repo).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(canonical(Path::new(&entries[0].path)), canonical(&repo));
    assert_eq!(entries[0].branch.as_deref(), Some("main"));
}

#[test]
fn list_worktrees_reports_linked_and_detached_checkouts() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    let feature = root.path().join("wt-feature");
    let detached = root.path().join("wt-detached");
    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &feature, "feature", false)
        .unwrap();
    git(
        &repo,
        &["worktree", "add", "--detach", detached.to_str().unwrap()],
    );

    let entries = GitCli::new().list_worktrees(&repo).unwrap();
    assert_eq!(entries.len(), 3);

    let main = entries
        .iter()
        .find(|entry| canonical(Path::new(&entry.path)) == canonical(&repo))
        .unwrap();
    assert_eq!(main.branch.as_deref(), Some("main"));

    let linked = entries
        .iter()
        .find(|entry| canonical(Path::new(&entry.path)) == canonical(&feature))
        .unwrap();
    assert_eq!(linked.branch.as_deref(), Some("feature"));

    let detached_entry = entries
        .iter()
        .find(|entry| canonical(Path::new(&entry.path)) == canonical(&detached))
        .unwrap();
    assert_eq!(detached_entry.branch, None);
}

#[test]
fn worktree_status_is_empty_on_a_clean_checkout() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 0);
    assert_eq!(status.untracked, 0);
    assert!(status.entries.is_empty());
}

#[test]
fn worktree_status_counts_untracked_paths_and_skips_node_modules() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    write_file(&repo, "file with space.txt", "new\n");
    write_file(&repo, "nested/a.txt", "n\n");
    write_file(&repo, "node_modules/pkg/index.js", "skip\n");

    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 0);
    assert_eq!(status.untracked, 2);

    let spaced = find_status(&status, "file with space.txt");
    assert!(spaced.is_untracked);
    assert_eq!(spaced.staged, '?');
    assert_eq!(spaced.unstaged, '?');
    assert_eq!(spaced.orig_path, None);

    let nested = find_status(&status, "nested");
    assert!(nested.is_untracked);

    assert!(
        status
            .entries
            .iter()
            .all(|entry| !status_path(entry).contains("node_modules"))
    );
}

#[test]
fn worktree_status_marks_an_unstaged_edit_as_uncommitted() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    write_file(&repo, "tracked.txt", "dirty\n");

    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 1);
    assert_eq!(status.untracked, 0);

    let edited = find_status(&status, "tracked.txt");
    assert!(!edited.is_untracked);
    assert_eq!(edited.staged, ' ');
    assert_eq!(edited.unstaged, 'M');
    assert_eq!(edited.orig_path, None);
}

#[test]
fn worktree_status_marks_a_staged_add() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    write_file(&repo, "added.txt", "new\n");
    git(&repo, &["add", "added.txt"]);

    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 1);
    assert_eq!(status.untracked, 0);

    let added = find_status(&status, "added.txt");
    assert!(!added.is_untracked);
    assert_eq!(added.staged, 'A');
    assert_eq!(added.unstaged, ' ');
}

#[test]
fn worktree_status_counts_a_file_once_when_staged_and_unstaged() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    write_file(&repo, "tracked.txt", "staged\n");
    git(&repo, &["add", "tracked.txt"]);
    write_file(&repo, "tracked.txt", "unstaged\n");

    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 1);
    assert_eq!(status.entries.len(), 1);

    let edited = find_status(&status, "tracked.txt");
    assert_eq!(edited.staged, 'M');
    assert_eq!(edited.unstaged, 'M');
}

#[test]
fn worktree_status_keeps_the_original_path_of_a_rename() {
    let root = TempDir::new().unwrap();
    let repo = init_committed_repo(&root);
    git(&repo, &["mv", "tracked.txt", "renamed.txt"]);

    let status = GitCli::new().get_worktree_status(&repo).unwrap();
    assert_eq!(status.uncommitted_tracked, 1);
    assert_eq!(status.untracked, 0);

    let renamed = find_status(&status, "renamed.txt");
    assert!(!renamed.is_untracked);
    assert_eq!(renamed.staged, 'R');
    assert_eq!(renamed.unstaged, ' ');
    assert_eq!(
        renamed.orig_path.as_deref(),
        Some(b"tracked.txt".as_slice())
    );
}

use std::{
    fs,
    path::{Path, PathBuf},
};

use git::{GitCli, GitCliError, GitService};
use git2::Repository;
use tempfile::TempDir;

fn write_file(base: &Path, rel: &str, content: &str) {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn configure_user(repo_path: &Path) {
    let repo = Repository::open(repo_path).unwrap();
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "Test User").unwrap();
    cfg.set_str("user.email", "test@example.com").unwrap();
}

fn init_repo(root: &TempDir) -> PathBuf {
    let repo_path = root.path().join("repo");
    GitService::new()
        .initialize_repo_with_main_branch(&repo_path)
        .unwrap();
    configure_user(&repo_path);
    repo_path
}

fn seed_tracked_files(repo_path: &Path) {
    write_file(repo_path, "keep.txt", "keep\n");
    write_file(repo_path, "gone.txt", "gone\n");
    write_file(repo_path, "file with space.txt", "space\n");
    let git = GitCli::new();
    git.git(repo_path, ["add", "."]).unwrap();
    git.commit(repo_path, "seed").unwrap();
}

fn cached_names(repo_path: &Path) -> Vec<String> {
    let git = GitCli::new();
    let out = git
        .git(repo_path, ["diff", "--cached", "--name-only"])
        .unwrap();
    let mut names: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    names.sort();
    names
}

fn head_message(repo_path: &Path) -> String {
    let repo = Repository::open(repo_path).unwrap();
    repo.head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .message()
        .unwrap()
        .trim()
        .to_string()
}

fn head_files(repo_path: &Path) -> Vec<String> {
    let git = GitCli::new();
    let out = git
        .git(repo_path, ["show", "--pretty=", "--name-only", "HEAD"])
        .unwrap();
    let mut names: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    names.sort();
    names
}

fn branch_exists(repo_path: &Path, name: &str) -> bool {
    let repo = Repository::open(repo_path).unwrap();
    repo.find_branch(name, git2::BranchType::Local).is_ok()
}

fn command_failed_message(err: GitCliError) -> String {
    match err {
        GitCliError::CommandFailed(msg) => msg,
        other => panic!("expected CommandFailed, got {other:?}"),
    }
}

#[test]
fn add_all_stages_worktree_changes_and_skips_untracked_node_modules() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();

    git.add_all(&repo_path).unwrap();
    assert!(
        cached_names(&repo_path).is_empty(),
        "clean tree should stay unstaged"
    );

    write_file(&repo_path, "keep.txt", "changed\n");
    fs::remove_file(repo_path.join("gone.txt")).unwrap();
    write_file(&repo_path, "added.txt", "new\n");
    write_file(&repo_path, "visible space.txt", "vis\n");
    write_file(&repo_path, "node_modules/pkg/index.js", "pkg\n");
    write_file(&repo_path, "nested/node_modules/x.js", "nested\n");

    git.add_all(&repo_path).unwrap();

    assert_eq!(
        cached_names(&repo_path),
        vec![
            "added.txt".to_string(),
            "gone.txt".to_string(),
            "keep.txt".to_string(),
            "visible space.txt".to_string(),
        ]
    );
    assert!(
        !cached_names(&repo_path)
            .iter()
            .any(|name| name.contains("node_modules")),
        "untracked node_modules must stay unstaged"
    );
    assert!(repo_path.join("node_modules/pkg/index.js").exists());
    assert!(repo_path.join("nested/node_modules/x.js").exists());
    assert_eq!(head_message(&repo_path), "seed");
}

#[test]
fn commit_records_only_staged_files() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();

    write_file(&repo_path, "staged.txt", "staged\n");
    git.git(&repo_path, ["add", "staged.txt"]).unwrap();
    write_file(&repo_path, "keep.txt", "unstaged edit\n");
    write_file(&repo_path, "untracked.txt", "leave me\n");

    git.commit(&repo_path, "record staged").unwrap();

    assert_eq!(head_message(&repo_path), "record staged");
    assert_eq!(head_files(&repo_path), vec!["staged.txt".to_string()]);
    assert!(cached_names(&repo_path).is_empty());
    assert_eq!(
        fs::read_to_string(repo_path.join("keep.txt")).unwrap(),
        "unstaged edit\n"
    );
    assert!(repo_path.join("untracked.txt").exists());
    let status = git.get_worktree_status(&repo_path).unwrap();
    assert!(status.uncommitted_tracked >= 1);
    assert!(status.untracked >= 1);
}

#[test]
fn commit_fails_when_nothing_is_staged() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();
    let before = head_message(&repo_path);

    write_file(&repo_path, "keep.txt", "dirty\n");
    write_file(&repo_path, "untracked.txt", "nope\n");

    let err = git.commit(&repo_path, "should fail").unwrap_err();
    let msg = command_failed_message(err).to_ascii_lowercase();
    assert!(
        msg.contains("nothing added to commit")
            || msg.contains("no changes added to commit")
            || msg.contains("nothing to commit"),
        "unexpected commit error: {msg}"
    );
    assert_eq!(head_message(&repo_path), before);
}

#[test]
fn delete_branch_removes_unused_local_branch_and_rejects_missing_or_checked_out() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();

    git.git(&repo_path, ["branch", "leftover"]).unwrap();
    git.git(&repo_path, ["checkout", "-b", "unmerged"]).unwrap();
    write_file(&repo_path, "extra.txt", "extra\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "unmerged work").unwrap();
    git.git(&repo_path, ["checkout", "main"]).unwrap();

    git.delete_branch(&repo_path, "leftover").unwrap();
    assert!(!branch_exists(&repo_path, "leftover"));

    git.delete_branch(&repo_path, "unmerged").unwrap();
    assert!(!branch_exists(&repo_path, "unmerged"));

    let missing = git.delete_branch(&repo_path, "missing").unwrap_err();
    let missing_msg = command_failed_message(missing).to_ascii_lowercase();
    assert!(
        missing_msg.contains("not found") || missing_msg.contains("missing"),
        "unexpected missing-branch error: {missing_msg}"
    );

    let current = git.delete_branch(&repo_path, "main").unwrap_err();
    let current_msg = command_failed_message(current).to_ascii_lowercase();
    assert!(
        current_msg.contains("used by worktree") || current_msg.contains("checked out"),
        "unexpected current-branch error: {current_msg}"
    );
    assert!(branch_exists(&repo_path, "main"));

    let worktree_path = td.path().join("wt-feature");
    git.git(&repo_path, ["branch", "feature"]).unwrap();
    git.worktree_add(&repo_path, &worktree_path, "feature", false)
        .unwrap();
    let linked = git.delete_branch(&repo_path, "feature").unwrap_err();
    let linked_msg = command_failed_message(linked).to_ascii_lowercase();
    assert!(
        linked_msg.contains("used by worktree") || linked_msg.contains("checked out"),
        "unexpected linked-worktree error: {linked_msg}"
    );
    assert!(branch_exists(&repo_path, "feature"));
}

#[test]
fn get_conflicted_files_lists_unmerged_paths_until_resolved_or_aborted() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();

    assert!(git.get_conflicted_files(&repo_path).unwrap().is_empty());

    git.git(&repo_path, ["checkout", "-b", "other"]).unwrap();
    write_file(&repo_path, "keep.txt", "other keep\n");
    write_file(&repo_path, "file with space.txt", "other space\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "other edits").unwrap();

    git.git(&repo_path, ["checkout", "main"]).unwrap();
    write_file(&repo_path, "keep.txt", "main keep\n");
    write_file(&repo_path, "file with space.txt", "main space\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "main edits").unwrap();

    let merge = git.git(&repo_path, ["merge", "other"]);
    assert!(merge.is_err(), "merge should stop on conflicts");

    let mut conflicted = git.get_conflicted_files(&repo_path).unwrap();
    conflicted.sort();
    assert_eq!(
        conflicted,
        vec!["file with space.txt".to_string(), "keep.txt".to_string()]
    );

    write_file(&repo_path, "keep.txt", "resolved keep\n");
    git.git(&repo_path, ["add", "keep.txt"]).unwrap();
    let remaining = git.get_conflicted_files(&repo_path).unwrap();
    assert_eq!(remaining, vec!["file with space.txt".to_string()]);

    git.git(&repo_path, ["merge", "--abort"]).unwrap();
    assert!(git.get_conflicted_files(&repo_path).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(repo_path.join("keep.txt")).unwrap(),
        "main keep\n"
    );
}

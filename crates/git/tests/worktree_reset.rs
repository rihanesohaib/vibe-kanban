use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git::{GitCli, GitService, GitServiceError};
use tempfile::TempDir;

fn write_file(base: &Path, rel: &str, content: &str) {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
}

fn git(repo: &Path, args: &[&str]) -> String {
    GitCli::new()
        .git(repo, args.iter().copied())
        .unwrap_or_else(|err| panic!("git {args:?} failed: {err}"))
}

fn configure_repo(repo: &Path) {
    git(repo, &["config", "user.name", "Test User"]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "commit.gpgsign", "false"]);
}

fn read_file(base: &Path, rel: &str) -> String {
    fs::read_to_string(base.join(rel)).unwrap()
}

fn head_oid(repo: &Path) -> String {
    git(repo, &["rev-parse", "HEAD"]).trim().to_string()
}

/// Main checkout stays on `main` at the second commit. The linked worktree is
/// on `feature` at that same commit, with `tracked.txt` and a committed ignore.
fn setup_feature_worktree(root: &TempDir) -> (PathBuf, PathBuf, String, String) {
    let repo = root.path().join("repo");
    let worktree = root.path().join("wt-feature");
    GitService::new()
        .initialize_repo_with_main_branch(&repo)
        .unwrap();
    configure_repo(&repo);

    write_file(&repo, "tracked.txt", "first\n");
    write_file(&repo, ".gitignore", "ignored.txt\n");
    git(&repo, &["add", "tracked.txt", ".gitignore"]);
    git(&repo, &["commit", "-m", "first"]);
    let first = head_oid(&repo);

    write_file(&repo, "tracked.txt", "second\n");
    git(&repo, &["commit", "-am", "second"]);
    let second = head_oid(&repo);

    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);

    (repo, worktree, first, second)
}

#[test]
fn reset_refuses_a_dirty_tracked_file_unless_forced() {
    let td = TempDir::new().unwrap();
    let (repo, worktree, first, second) = setup_feature_worktree(&td);
    let service = GitService::new();

    write_file(&worktree, "tracked.txt", "dirty\n");

    let err = service
        .reset_worktree_to_commit(&worktree, &first, false)
        .unwrap_err();
    match err {
        GitServiceError::WorktreeDirty(branch, files) => {
            assert_eq!(branch, "feature");
            assert!(
                files.contains("tracked.txt"),
                "dirty refusal should name tracked.txt, got {files}"
            );
        }
        other => panic!("expected WorktreeDirty, got {other:?}"),
    }
    assert_eq!(head_oid(&worktree), second);
    assert_eq!(read_file(&worktree, "tracked.txt"), "dirty\n");
    assert_eq!(head_oid(&repo), second);
    assert_eq!(read_file(&repo, "tracked.txt"), "second\n");

    service
        .reset_worktree_to_commit(&worktree, &first, true)
        .unwrap();
    assert_eq!(head_oid(&worktree), first);
    assert_eq!(read_file(&worktree, "tracked.txt"), "first\n");
    assert_eq!(head_oid(&repo), second);
    assert_eq!(read_file(&repo, "tracked.txt"), "second\n");
    assert_eq!(
        git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
}

#[test]
fn non_force_reset_moves_head_and_keeps_untracked_files() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, first, _second) = setup_feature_worktree(&td);
    let service = GitService::new();

    write_file(&worktree, "scratch.txt", "keep me\n");
    write_file(&worktree, "nested/note.txt", "also keep\n");

    service
        .reset_worktree_to_commit(&worktree, &first, false)
        .unwrap();

    assert_eq!(head_oid(&worktree), first);
    assert_eq!(read_file(&worktree, "tracked.txt"), "first\n");
    assert_eq!(read_file(&worktree, "scratch.txt"), "keep me\n");
    assert_eq!(read_file(&worktree, "nested/note.txt"), "also keep\n");
}

#[test]
fn force_reset_removes_untracked_files_and_keeps_ignored_files() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, first, _second) = setup_feature_worktree(&td);
    let service = GitService::new();

    write_file(&worktree, "tracked.txt", "dirty\n");
    write_file(&worktree, "scratch.txt", "gone\n");
    write_file(&worktree, "nested/note.txt", "gone\n");
    write_file(&worktree, "ignored.txt", "secret\n");

    service
        .reset_worktree_to_commit(&worktree, &first, true)
        .unwrap();

    assert_eq!(head_oid(&worktree), first);
    assert_eq!(read_file(&worktree, "tracked.txt"), "first\n");
    assert!(!worktree.join("scratch.txt").exists());
    assert!(!worktree.join("nested").exists());
    assert_eq!(read_file(&worktree, "ignored.txt"), "secret\n");
}

#[test]
fn failed_reset_does_not_clean_untracked_files() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, _first, second) = setup_feature_worktree(&td);
    let service = GitService::new();

    write_file(&worktree, "scratch.txt", "still here\n");

    let err = service
        .reset_worktree_to_commit(&worktree, "not-a-commit", true)
        .unwrap_err();
    match err {
        GitServiceError::InvalidRepository(message) => {
            assert!(
                message.contains("git reset --hard failed"),
                "unexpected error: {message}"
            );
        }
        other => panic!("expected InvalidRepository, got {other:?}"),
    }
    assert_eq!(head_oid(&worktree), second);
    assert_eq!(read_file(&worktree, "tracked.txt"), "second\n");
    assert_eq!(read_file(&worktree, "scratch.txt"), "still here\n");
}

#[test]
fn reconcile_skips_a_dirty_reset_unless_forced() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, first, second) = setup_feature_worktree(&td);
    let service = GitService::new();

    write_file(&worktree, "tracked.txt", "dirty\n");

    let skipped = service.reconcile_worktree_to_commit(
        &worktree,
        &first,
        git::WorktreeResetOptions::new(true, false, true, false),
    );
    assert!(skipped.needed);
    assert!(!skipped.applied);
    assert_eq!(head_oid(&worktree), second);
    assert_eq!(read_file(&worktree, "tracked.txt"), "dirty\n");

    let forced = service.reconcile_worktree_to_commit(
        &worktree,
        &first,
        git::WorktreeResetOptions::new(true, true, true, false),
    );
    assert!(forced.needed);
    assert!(forced.applied);
    assert_eq!(head_oid(&worktree), first);
    assert_eq!(read_file(&worktree, "tracked.txt"), "first\n");
}

#[test]
fn reconcile_is_a_noop_when_head_already_matches_and_tree_is_clean() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, _first, second) = setup_feature_worktree(&td);
    let service = GitService::new();

    let outcome = service.reconcile_worktree_to_commit(
        &worktree,
        &second,
        git::WorktreeResetOptions::new(true, true, false, false),
    );
    assert!(!outcome.needed);
    assert!(!outcome.applied);
    assert_eq!(head_oid(&worktree), second);
    assert_eq!(read_file(&worktree, "tracked.txt"), "second\n");
}

#[test]
fn reconcile_reports_needed_without_resetting_when_perform_reset_is_false() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree, first, second) = setup_feature_worktree(&td);
    let service = GitService::new();

    let outcome = service.reconcile_worktree_to_commit(
        &worktree,
        &first,
        git::WorktreeResetOptions::new(false, true, false, false),
    );
    assert!(outcome.needed);
    assert!(!outcome.applied);
    assert_eq!(head_oid(&worktree), second);
    assert_eq!(read_file(&worktree, "tracked.txt"), "second\n");
}

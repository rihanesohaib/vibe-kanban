use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git::{GitCli, GitCliError, GitService};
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

fn git_allow_fail(repo: &Path, args: &[&str]) {
    let _ = GitCli::new().git(repo, args.iter().copied());
}

fn configure_repo(repo: &Path) {
    git(repo, &["config", "user.name", "Test User"]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "commit.gpgsign", "false"]);
}

fn init_committed_repo(root: &TempDir) -> PathBuf {
    let path = root.path().join("repo");
    GitService::new()
        .initialize_repo_with_main_branch(&path)
        .unwrap();
    configure_repo(&path);
    write_file(&path, "tracked.txt", "base\n");
    git(&path, &["add", "tracked.txt"]);
    git(&path, &["commit", "-m", "initial"]);
    path
}

fn init_unborn_repo(root: &TempDir) -> PathBuf {
    let path = root.path().join("unborn");
    fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-b", "main"]);
    configure_repo(&path);
    path
}

fn assert_no_conflict_ops(cli: &GitCli, repo: &Path) {
    assert!(!cli.is_rebase_in_progress(repo).unwrap());
    assert!(!cli.is_merge_in_progress(repo).unwrap());
    assert!(!cli.is_cherry_pick_in_progress(repo).unwrap());
    assert!(!cli.is_revert_in_progress(repo).unwrap());
}

fn diverge_for_conflict(repo: &Path) {
    git(repo, &["checkout", "-b", "other"]);
    write_file(repo, "tracked.txt", "from other\n");
    git(repo, &["commit", "-am", "other change"]);
    git(repo, &["checkout", "main"]);
    write_file(repo, "tracked.txt", "from main\n");
    git(repo, &["commit", "-am", "main change"]);
}

#[test]
fn has_changes_tracks_untracked_unstaged_and_staged_edits() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let cli = GitCli::new();

    assert!(!cli.has_changes(&repo).unwrap());

    write_file(&repo, "fresh.txt", "new\n");
    assert!(cli.has_changes(&repo).unwrap());
    git(&repo, &["clean", "-fd"]);
    assert!(!cli.has_changes(&repo).unwrap());

    write_file(&repo, "tracked.txt", "edited\n");
    assert!(cli.has_changes(&repo).unwrap());
    git(&repo, &["checkout", "--", "tracked.txt"]);
    assert!(!cli.has_changes(&repo).unwrap());

    write_file(&repo, "tracked.txt", "staged\n");
    git(&repo, &["add", "tracked.txt"]);
    assert!(cli.has_changes(&repo).unwrap());
    git(&repo, &["commit", "-m", "staged edit"]);
    assert!(!cli.has_changes(&repo).unwrap());
}

#[test]
fn has_changes_ignores_gitignored_files_and_sees_unborn_adds() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let cli = GitCli::new();

    write_file(&repo, ".gitignore", "secret.txt\n");
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-m", "ignore secrets"]);
    write_file(&repo, "secret.txt", "hidden\n");
    assert!(!cli.has_changes(&repo).unwrap());

    let unborn = init_unborn_repo(&td);
    assert!(!cli.has_changes(&unborn).unwrap());
    write_file(&unborn, "first.txt", "hello\n");
    assert!(cli.has_changes(&unborn).unwrap());
}

#[test]
fn has_staged_changes_requires_an_index_difference() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let cli = GitCli::new();

    assert!(!cli.has_staged_changes(&repo).unwrap());

    write_file(&repo, "fresh.txt", "untracked\n");
    assert!(!cli.has_staged_changes(&repo).unwrap());
    git(&repo, &["clean", "-fd"]);

    write_file(&repo, "tracked.txt", "unstaged\n");
    assert!(!cli.has_staged_changes(&repo).unwrap());

    git(&repo, &["add", "tracked.txt"]);
    assert!(cli.has_staged_changes(&repo).unwrap());

    write_file(&repo, "tracked.txt", "staged then edited again\n");
    assert!(cli.has_staged_changes(&repo).unwrap());

    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "save staged"]);
    assert!(!cli.has_staged_changes(&repo).unwrap());
}

#[test]
fn has_staged_changes_is_false_on_an_unborn_branch_until_add() {
    let td = TempDir::new().unwrap();
    let repo = init_unborn_repo(&td);
    let cli = GitCli::new();

    assert!(!cli.has_staged_changes(&repo).unwrap());
    write_file(&repo, "first.txt", "hello\n");
    assert!(!cli.has_staged_changes(&repo).unwrap());
    git(&repo, &["add", "first.txt"]);
    assert!(cli.has_staged_changes(&repo).unwrap());
}

#[test]
fn staged_changes_stay_inside_the_worktree_that_owns_the_index() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let worktree = td.path().join("wt-feature");
    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);

    write_file(&worktree, "tracked.txt", "feature staged\n");
    git(&worktree, &["add", "tracked.txt"]);

    let cli = GitCli::new();
    assert!(cli.has_staged_changes(&worktree).unwrap());
    assert!(!cli.has_staged_changes(&repo).unwrap());
    assert!(cli.has_changes(&worktree).unwrap());
    assert!(!cli.has_changes(&repo).unwrap());
}

#[test]
fn get_remote_url_returns_the_fetch_url_and_errors_when_missing() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let cli = GitCli::new();

    let missing = cli.get_remote_url(&repo, "origin").unwrap_err();
    match missing {
        GitCliError::CommandFailed(message) => {
            assert!(
                message.contains("origin"),
                "missing remote error should name origin, got {message}"
            );
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }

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
    git(
        &repo,
        &[
            "remote",
            "add",
            "upstream",
            "https://example.com/upstream.git",
        ],
    );

    assert_eq!(
        cli.get_remote_url(&repo, "origin").unwrap(),
        "https://example.com/fetch.git"
    );
    assert_eq!(
        cli.get_remote_url(&repo, "upstream").unwrap(),
        "https://example.com/upstream.git"
    );
    assert!(cli.get_remote_url(&repo, "orig").is_err());
}

#[test]
fn conflict_detectors_are_false_on_a_clean_checkout() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    let cli = GitCli::new();
    assert_no_conflict_ops(&cli, &repo);

    cli.abort_rebase(&repo).unwrap();
    cli.abort_merge(&repo).unwrap();
    cli.abort_cherry_pick(&repo).unwrap();
    cli.abort_revert(&repo).unwrap();
    assert_no_conflict_ops(&cli, &repo);

    let err = cli.continue_rebase(&repo).unwrap_err();
    match err {
        GitCliError::CommandFailed(message) => {
            assert_eq!(message, "No rebase in progress");
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
}

#[test]
fn merge_conflict_is_detected_until_abort() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    diverge_for_conflict(&repo);
    git_allow_fail(&repo, &["merge", "other"]);

    let cli = GitCli::new();
    assert!(cli.is_merge_in_progress(&repo).unwrap());
    assert!(!cli.is_cherry_pick_in_progress(&repo).unwrap());
    assert!(!cli.is_revert_in_progress(&repo).unwrap());
    assert!(
        cli.get_conflicted_files(&repo)
            .unwrap()
            .iter()
            .any(|path| path == "tracked.txt")
    );

    cli.abort_merge(&repo).unwrap();
    assert!(!cli.is_merge_in_progress(&repo).unwrap());
    assert!(cli.get_conflicted_files(&repo).unwrap().is_empty());
}

#[test]
fn cherry_pick_conflict_is_detected_until_abort() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    git(&repo, &["checkout", "-b", "topic"]);
    write_file(&repo, "tracked.txt", "from topic\n");
    git(&repo, &["commit", "-am", "topic change"]);
    let topic = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    git(&repo, &["checkout", "main"]);
    write_file(&repo, "tracked.txt", "from main\n");
    git(&repo, &["commit", "-am", "main change"]);
    git_allow_fail(&repo, &["cherry-pick", &topic]);

    let cli = GitCli::new();
    assert!(cli.is_cherry_pick_in_progress(&repo).unwrap());
    assert!(!cli.is_merge_in_progress(&repo).unwrap());
    assert!(!cli.is_revert_in_progress(&repo).unwrap());

    cli.abort_cherry_pick(&repo).unwrap();
    assert!(!cli.is_cherry_pick_in_progress(&repo).unwrap());
}

#[test]
fn revert_conflict_is_detected_until_abort() {
    let td = TempDir::new().unwrap();
    let repo = init_committed_repo(&td);
    write_file(&repo, "tracked.txt", "second\n");
    git(&repo, &["commit", "-am", "second"]);
    let second = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    write_file(&repo, "tracked.txt", "third\n");
    git(&repo, &["commit", "-am", "third"]);
    git_allow_fail(&repo, &["revert", "--no-edit", &second]);

    let cli = GitCli::new();
    assert!(cli.is_revert_in_progress(&repo).unwrap());
    assert!(!cli.is_merge_in_progress(&repo).unwrap());
    assert!(!cli.is_cherry_pick_in_progress(&repo).unwrap());

    cli.abort_revert(&repo).unwrap();
    assert!(!cli.is_revert_in_progress(&repo).unwrap());
}

fn start_conflicted_worktree_rebase(root: &TempDir, apply_backend: bool) -> (PathBuf, PathBuf) {
    let repo = init_committed_repo(root);
    let worktree = root.path().join("wt-feature");
    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);

    write_file(&worktree, "tracked.txt", "from feature\n");
    git(&worktree, &["commit", "-am", "feature change"]);
    write_file(&repo, "tracked.txt", "from main\n");
    git(&repo, &["commit", "-am", "main change"]);

    if apply_backend {
        git_allow_fail(&worktree, &["rebase", "--apply", "main"]);
    } else {
        git_allow_fail(&worktree, &["rebase", "main"]);
    }
    (repo, worktree)
}

#[test]
fn linked_worktree_rebase_merge_is_detected_and_blocks_rebase_onto() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree) = start_conflicted_worktree_rebase(&td, false);
    let cli = GitCli::new();

    assert!(cli.is_rebase_in_progress(&worktree).unwrap());
    assert!(!cli.is_merge_in_progress(&worktree).unwrap());

    let err = cli
        .rebase_onto(&worktree, "main", "main", "feature")
        .unwrap_err();
    assert!(matches!(err, GitCliError::RebaseInProgress));

    cli.abort_rebase(&worktree).unwrap();
    assert!(!cli.is_rebase_in_progress(&worktree).unwrap());
}

#[test]
fn linked_worktree_rebase_apply_is_detected_until_quit() {
    let td = TempDir::new().unwrap();
    let (_repo, worktree) = start_conflicted_worktree_rebase(&td, true);
    let cli = GitCli::new();

    let apply_dir = git(&worktree, &["rev-parse", "--git-path", "rebase-apply"]);
    assert!(
        Path::new(apply_dir.trim()).exists(),
        "expected rebase-apply state at {}",
        apply_dir.trim()
    );
    assert!(cli.is_rebase_in_progress(&worktree).unwrap());

    cli.quit_rebase(&worktree).unwrap();
    assert!(!cli.is_rebase_in_progress(&worktree).unwrap());
}

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git::{ConflictOp, GitCli, GitCliError, GitService};
use git2::{Repository, build::CheckoutBuilder};
use tempfile::TempDir;

fn write_file<P: AsRef<Path>>(base: P, rel: &str, content: &str) {
    let path = base.as_ref().join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut f = fs::File::create(&path).unwrap();
    f.write_all(content.as_bytes()).unwrap();
}

fn commit_all(repo: &Repository, message: &str) {
    let mut index = repo.index().unwrap();
    index
        .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = repo.signature().unwrap();
    let parents: Vec<git2::Commit> = match repo.head() {
        Ok(h) => vec![h.peel_to_commit().unwrap()],
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => vec![],
        Err(e) => panic!("failed to read HEAD: {e}"),
    };
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
    let update_ref = if repo.head().is_ok() {
        Some("HEAD")
    } else {
        None
    };
    repo.commit(update_ref, &sig, &sig, message, &tree, &parent_refs)
        .unwrap();
}

fn checkout_branch(repo: &Repository, name: &str) {
    repo.set_head(&format!("refs/heads/{name}")).unwrap();
    let mut co = CheckoutBuilder::new();
    co.force();
    repo.checkout_head(Some(&mut co)).unwrap();
}

fn create_branch_from_head(repo: &Repository, name: &str) {
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    let _ = repo.branch(name, &head, true).unwrap();
}

fn configure_user(repo: &Repository) {
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "Test User").unwrap();
    cfg.set_str("user.email", "test@example.com").unwrap();
}

fn add_path(repo_path: &Path, path: &str) {
    GitCli::new().git(repo_path, ["add", path]).unwrap();
}

fn head_branch(repo_path: &Path) -> String {
    let repo = Repository::open(repo_path).unwrap();
    repo.head()
        .unwrap()
        .shorthand()
        .unwrap_or("HEAD")
        .to_string()
}

fn head_oid(repo_path: &Path) -> String {
    let repo = Repository::open(repo_path).unwrap();
    repo.head().unwrap().target().unwrap().to_string()
}

fn parent_oid(repo_path: &Path) -> String {
    let repo = Repository::open(repo_path).unwrap();
    let commit = repo.head().unwrap().peel_to_commit().unwrap();
    commit.parent_id(0).unwrap().to_string()
}

fn branch_oid(repo_path: &Path, name: &str) -> String {
    let repo = Repository::open(repo_path).unwrap();
    repo.find_branch(name, git2::BranchType::Local)
        .unwrap()
        .get()
        .target()
        .unwrap()
        .to_string()
}

fn setup_clean_rebase_worktree(root: &TempDir) -> (PathBuf, PathBuf) {
    let repo_path = root.path().join("repo");
    let worktree_path = root.path().join("wt-feature");

    let service = GitService::new();
    service
        .initialize_repo_with_main_branch(&repo_path)
        .expect("init repo");

    let repo = Repository::open(&repo_path).unwrap();
    configure_user(&repo);
    checkout_branch(&repo, "main");

    write_file(&repo_path, "common.txt", "base\n");
    commit_all(&repo, "initial main commit");

    create_branch_from_head(&repo, "old-base");
    checkout_branch(&repo, "old-base");
    write_file(&repo_path, "base.txt", "from old-base\n");
    commit_all(&repo, "old-base commit");

    checkout_branch(&repo, "main");
    create_branch_from_head(&repo, "new-base");
    checkout_branch(&repo, "new-base");
    write_file(&repo_path, "base.txt", "from new-base\n");
    commit_all(&repo, "new-base commit");

    checkout_branch(&repo, "old-base");
    create_branch_from_head(&repo, "feature");

    service
        .add_worktree(&repo_path, &worktree_path, "feature", false)
        .expect("create worktree");

    write_file(&worktree_path, "feat.txt", "feat change\n");
    let wt_repo = Repository::open(&worktree_path).unwrap();
    commit_all(&wt_repo, "feature commit");

    (repo_path, worktree_path)
}

fn setup_conflict_rebase_worktree(root: &TempDir) -> (PathBuf, PathBuf) {
    let repo_path = root.path().join("repo");
    let worktree_path = root.path().join("wt-feature");

    let service = GitService::new();
    service
        .initialize_repo_with_main_branch(&repo_path)
        .expect("init repo");

    let repo = Repository::open(&repo_path).unwrap();
    configure_user(&repo);
    checkout_branch(&repo, "main");

    write_file(&repo_path, "conflict.txt", "base\n");
    commit_all(&repo, "initial main commit");

    create_branch_from_head(&repo, "old-base");
    checkout_branch(&repo, "old-base");
    write_file(&repo_path, "conflict.txt", "old-base version\n");
    commit_all(&repo, "old-base change");

    create_branch_from_head(&repo, "feature");

    checkout_branch(&repo, "main");
    create_branch_from_head(&repo, "new-base");
    checkout_branch(&repo, "new-base");
    write_file(&repo_path, "conflict.txt", "new-base version\n");
    commit_all(&repo, "new-base change");

    service
        .add_worktree(&repo_path, &worktree_path, "feature", false)
        .expect("create worktree");
    let wt_repo = Repository::open(&worktree_path).unwrap();
    write_file(&worktree_path, "conflict.txt", "feature version\n");
    commit_all(&wt_repo, "feature conflicting change");

    (repo_path, worktree_path)
}

fn start_conflicted_cli_rebase(worktree_path: &Path) {
    let git = GitCli::new();
    let err = git
        .rebase_onto(worktree_path, "new-base", "old-base", "feature")
        .expect_err("rebase should stop on the conflict");
    assert!(
        matches!(err, GitCliError::CommandFailed(_)),
        "conflict should surface as a command failure: {err:?}"
    );
    assert!(
        git.is_rebase_in_progress(worktree_path).unwrap(),
        "linked worktree should report the paused rebase"
    );
}

fn resolve_conflict(worktree_path: &Path, content: &str) {
    write_file(worktree_path, "conflict.txt", content);
    add_path(worktree_path, "conflict.txt");
}

#[test]
fn rebase_onto_replays_unique_commits_onto_new_base() {
    let td = TempDir::new().unwrap();
    let (repo_path, worktree_path) = setup_clean_rebase_worktree(&td);
    let git = GitCli::new();
    let new_base = branch_oid(&repo_path, "new-base");

    git.rebase_onto(&worktree_path, "new-base", "old-base", "feature")
        .expect("clean rebase should succeed");

    assert_eq!(head_branch(&worktree_path), "feature");
    assert_eq!(parent_oid(&worktree_path), new_base);
    assert_eq!(
        fs::read_to_string(worktree_path.join("feat.txt")).unwrap(),
        "feat change\n"
    );
    assert_eq!(
        fs::read_to_string(worktree_path.join("base.txt")).unwrap(),
        "from new-base\n"
    );
    assert!(
        !git.is_rebase_in_progress(&worktree_path).unwrap(),
        "successful rebase should leave no rebase metadata"
    );
    assert_eq!(
        head_branch(&repo_path),
        "old-base",
        "rebasing the linked worktree must not move the main checkout"
    );
}

#[test]
fn rebase_onto_conflict_pauses_and_refuses_a_second_rebase() {
    let td = TempDir::new().unwrap();
    let (_repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let git = GitCli::new();

    start_conflicted_cli_rebase(&worktree_path);
    assert_eq!(
        git.get_conflicted_files(&worktree_path).unwrap(),
        vec!["conflict.txt".to_string()]
    );

    let err = git
        .rebase_onto(&worktree_path, "new-base", "old-base", "feature")
        .expect_err("second rebase must refuse while one is paused");
    assert!(
        matches!(err, GitCliError::RebaseInProgress),
        "paused rebase should be reported, not aborted: {err:?}"
    );
    assert!(git.is_rebase_in_progress(&worktree_path).unwrap());
}

#[test]
fn continue_rebase_requires_an_active_rebase_and_resolved_files() {
    let td = TempDir::new().unwrap();
    let (_repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let git = GitCli::new();

    let idle = git
        .continue_rebase(&worktree_path)
        .expect_err("continue with no rebase should fail");
    match idle {
        GitCliError::CommandFailed(msg) => {
            assert!(
                msg.contains("No rebase in progress"),
                "unexpected idle continue error: {msg}"
            );
        }
        other => panic!("unexpected idle continue error: {other:?}"),
    }

    start_conflicted_cli_rebase(&worktree_path);
    let unresolved = git
        .continue_rebase(&worktree_path)
        .expect_err("continue with unresolved conflicts should fail");
    assert!(
        matches!(unresolved, GitCliError::CommandFailed(_)),
        "unresolved continue should fail: {unresolved:?}"
    );
    assert!(git.is_rebase_in_progress(&worktree_path).unwrap());
    assert_eq!(
        git.get_conflicted_files(&worktree_path).unwrap(),
        vec!["conflict.txt".to_string()]
    );
}

#[test]
fn continue_rebase_finishes_after_conflicts_are_resolved() {
    let td = TempDir::new().unwrap();
    let (repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let git = GitCli::new();
    let new_base = branch_oid(&repo_path, "new-base");

    start_conflicted_cli_rebase(&worktree_path);
    resolve_conflict(&worktree_path, "resolved version\n");

    git.continue_rebase(&worktree_path)
        .expect("continue should finish the rebase");

    assert!(!git.is_rebase_in_progress(&worktree_path).unwrap());
    assert!(git.get_conflicted_files(&worktree_path).unwrap().is_empty());
    assert_eq!(head_branch(&worktree_path), "feature");
    assert_eq!(parent_oid(&worktree_path), new_base);
    assert_eq!(
        fs::read_to_string(worktree_path.join("conflict.txt")).unwrap(),
        "resolved version\n"
    );
}

#[test]
fn abort_rebase_restores_the_pre_rebase_branch() {
    let td = TempDir::new().unwrap();
    let (_repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let git = GitCli::new();
    let before = head_oid(&worktree_path);

    git.abort_rebase(&worktree_path)
        .expect("abort with no rebase is a no-op");
    assert_eq!(head_oid(&worktree_path), before);

    start_conflicted_cli_rebase(&worktree_path);
    git.abort_rebase(&worktree_path)
        .expect("abort should restore the feature branch");

    assert!(!git.is_rebase_in_progress(&worktree_path).unwrap());
    assert_eq!(head_branch(&worktree_path), "feature");
    assert_eq!(head_oid(&worktree_path), before);
    assert_eq!(
        fs::read_to_string(worktree_path.join("conflict.txt")).unwrap(),
        "feature version\n"
    );
}

#[test]
fn quit_rebase_is_a_noop_when_idle() {
    let td = TempDir::new().unwrap();
    let (_repo_path, worktree_path) = setup_clean_rebase_worktree(&td);
    let git = GitCli::new();
    let before = head_oid(&worktree_path);

    git.quit_rebase(&worktree_path)
        .expect("quit with no rebase is a no-op");
    assert_eq!(head_oid(&worktree_path), before);
    assert_eq!(head_branch(&worktree_path), "feature");
}

#[test]
fn service_continue_and_abort_recover_a_conflicted_rebase() {
    let td = TempDir::new().unwrap();
    let (repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let service = GitService::new();
    let before = head_oid(&worktree_path);

    let conflict = service
        .rebase_branch(
            &repo_path,
            &worktree_path,
            "new-base",
            "old-base",
            "feature",
        )
        .expect_err("service rebase should stop on the conflict");
    match conflict {
        git::GitServiceError::MergeConflicts {
            conflicted_files, ..
        } => {
            assert_eq!(conflicted_files, vec!["conflict.txt".to_string()]);
        }
        other => panic!("expected merge conflicts, got {other:?}"),
    }
    assert!(matches!(
        service.detect_conflict_op(&worktree_path).unwrap(),
        Some(ConflictOp::Rebase)
    ));

    let unresolved = service
        .continue_rebase(&worktree_path)
        .expect_err("service continue should fail while files are unmerged");
    assert!(
        format!("{unresolved}").contains("rebase --continue failed"),
        "unexpected continue error: {unresolved}"
    );

    service
        .abort_conflicts(&worktree_path)
        .expect("abort_conflicts should restore a conflicted rebase");
    assert_eq!(head_oid(&worktree_path), before);
    assert_eq!(
        fs::read_to_string(worktree_path.join("conflict.txt")).unwrap(),
        "feature version\n"
    );
    assert!(
        service
            .detect_conflict_op(&worktree_path)
            .unwrap()
            .is_none()
    );

    service
        .rebase_branch(
            &repo_path,
            &worktree_path,
            "new-base",
            "old-base",
            "feature",
        )
        .expect_err("second rebase should conflict again");
    resolve_conflict(&worktree_path, "resolved version\n");
    service
        .continue_rebase(&worktree_path)
        .expect("service continue should finish after resolve");

    assert_eq!(head_branch(&worktree_path), "feature");
    assert_eq!(
        parent_oid(&worktree_path),
        branch_oid(&repo_path, "new-base")
    );
    assert_eq!(
        fs::read_to_string(worktree_path.join("conflict.txt")).unwrap(),
        "resolved version\n"
    );
    assert!(
        service
            .detect_conflict_op(&worktree_path)
            .unwrap()
            .is_none()
    );
}

#[test]
fn abort_conflicts_quits_a_rebase_with_no_remaining_conflicts() {
    let td = TempDir::new().unwrap();
    let (repo_path, worktree_path) = setup_conflict_rebase_worktree(&td);
    let service = GitService::new();

    service
        .rebase_branch(
            &repo_path,
            &worktree_path,
            "new-base",
            "old-base",
            "feature",
        )
        .expect_err("rebase should pause on the conflict");
    resolve_conflict(&worktree_path, "resolved version\n");
    assert!(
        service
            .get_conflicted_files(&worktree_path)
            .unwrap()
            .is_empty()
    );
    assert!(service.is_rebase_in_progress(&worktree_path).unwrap());

    service
        .abort_conflicts(&worktree_path)
        .expect("resolved rebase with no continue should quit metadata");

    assert!(!service.is_rebase_in_progress(&worktree_path).unwrap());
    assert!(
        service
            .get_conflicted_files(&worktree_path)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(worktree_path.join("conflict.txt")).unwrap(),
        "resolved version\n"
    );
}

#[test]
fn abort_conflicts_is_a_noop_when_idle() {
    let td = TempDir::new().unwrap();
    let (_repo_path, worktree_path) = setup_clean_rebase_worktree(&td);
    let service = GitService::new();
    let before = head_oid(&worktree_path);

    service
        .abort_conflicts(&worktree_path)
        .expect("idle abort_conflicts should succeed");
    assert_eq!(head_oid(&worktree_path), before);
    assert!(
        service
            .detect_conflict_op(&worktree_path)
            .unwrap()
            .is_none()
    );
}

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git::{GitCli, GitCliError, GitService, GitServiceError};
use git2::Repository;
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

fn read_file(base: &Path, rel: &str) -> String {
    fs::read_to_string(base.join(rel)).unwrap()
}

fn head_oid(repo: &Path) -> String {
    git(repo, &["rev-parse", "HEAD"]).trim().to_string()
}

fn remote_oid(remote: &Path, branch: &str) -> String {
    git(remote, &["rev-parse", &format!("refs/heads/{branch}")])
        .trim()
        .to_string()
}

/// Local repo on `main` with `tracked.txt`, a bare `origin`, and a linked
/// worktree on `feature` that has one extra commit.
fn setup_push_worktree(root: &TempDir) -> (PathBuf, PathBuf, PathBuf, String) {
    let repo = root.path().join("repo");
    let worktree = root.path().join("wt-feature");
    let remote = root.path().join("remote.git");
    Repository::init_bare(&remote).unwrap();
    let remote_url = remote.to_str().unwrap().to_string();

    GitService::new()
        .initialize_repo_with_main_branch(&repo)
        .unwrap();
    configure_repo(&repo);
    write_file(&repo, "tracked.txt", "base\n");
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "initial"]);
    git(&repo, &["remote", "add", "origin", &remote_url]);
    git(&repo, &["push", "origin", "main"]);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);

    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);
    write_file(&worktree, "feat.txt", "from feature\n");
    git(&worktree, &["add", "feat.txt"]);
    git(&worktree, &["commit", "-m", "feature commit"]);

    (repo, worktree, remote, remote_url)
}

fn setup_conflict_worktree(root: &TempDir) -> (PathBuf, PathBuf) {
    let repo = root.path().join("repo");
    let worktree = root.path().join("wt-feature");
    GitService::new()
        .initialize_repo_with_main_branch(&repo)
        .unwrap();
    configure_repo(&repo);
    write_file(&repo, "tracked.txt", "base\n");
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "initial"]);

    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);

    write_file(&worktree, "tracked.txt", "from feature\n");
    git(&worktree, &["commit", "-am", "feature change"]);
    write_file(&repo, "tracked.txt", "from main\n");
    git(&repo, &["commit", "-am", "main change"]);

    (repo, worktree)
}

#[test]
fn push_to_remote_refuses_a_dirty_tracked_file() {
    let td = TempDir::new().unwrap();
    let (repo, worktree, remote, _) = setup_push_worktree(&td);
    let feature_oid = head_oid(&worktree);
    let service = GitService::new();

    write_file(&worktree, "tracked.txt", "dirty\n");

    let err = service
        .push_to_remote(&worktree, "feature", false)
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

    assert_eq!(head_oid(&worktree), feature_oid);
    assert_eq!(read_file(&worktree, "tracked.txt"), "dirty\n");
    assert!(
        GitCli::new()
            .git(&remote, ["rev-parse", "--verify", "refs/heads/feature"])
            .is_err(),
        "dirty push must not create the remote branch"
    );
    assert_eq!(
        git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
    assert_eq!(read_file(&repo, "tracked.txt"), "base\n");
}

#[test]
fn push_to_remote_allows_untracked_files_and_sets_upstream() {
    let td = TempDir::new().unwrap();
    let (repo, worktree, remote, _) = setup_push_worktree(&td);
    let feature_oid = head_oid(&worktree);
    let service = GitService::new();

    write_file(&worktree, "scratch.txt", "keep me\n");

    service
        .push_to_remote(&worktree, "feature", false)
        .expect("untracked files should not block push");

    assert_eq!(remote_oid(&remote, "feature"), feature_oid);
    assert_eq!(
        git(&worktree, &["rev-parse", "refs/remotes/origin/feature"]).trim(),
        feature_oid
    );
    assert_eq!(
        git(
            &worktree,
            &["rev-parse", "--abbrev-ref", "feature@{upstream}"]
        )
        .trim(),
        "origin/feature"
    );
    assert_eq!(read_file(&worktree, "scratch.txt"), "keep me\n");
    assert_eq!(head_oid(&worktree), feature_oid);
    assert_eq!(
        git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
}

#[test]
fn force_push_rewrites_a_diverged_remote_branch() {
    let td = TempDir::new().unwrap();
    let remote = td.path().join("remote.git");
    Repository::init_bare(&remote).unwrap();
    let remote_url = remote.to_str().unwrap().to_string();

    let seed = td.path().join("seed");
    GitService::new()
        .initialize_repo_with_main_branch(&seed)
        .unwrap();
    configure_repo(&seed);
    write_file(&seed, "file.txt", "seed\n");
    git(&seed, &["add", "file.txt"]);
    git(&seed, &["commit", "-m", "seed"]);
    git(&seed, &["remote", "add", "origin", &remote_url]);
    git(&seed, &["push", "origin", "main"]);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);

    let local = td.path().join("local");
    git(td.path(), &["clone", &remote_url, local.to_str().unwrap()]);
    configure_repo(&local);
    write_file(&local, "file.txt", "local\n");
    git(&local, &["commit", "-am", "local commit"]);
    let local_oid = head_oid(&local);

    let updater = td.path().join("updater");
    git(
        td.path(),
        &["clone", &remote_url, updater.to_str().unwrap()],
    );
    configure_repo(&updater);
    write_file(&updater, "file.txt", "upstream\n");
    git(&updater, &["commit", "-am", "upstream commit"]);
    git(&updater, &["push", "origin", "main"]);
    let upstream_oid = head_oid(&updater);
    assert_ne!(local_oid, upstream_oid);

    let cli = GitCli::new();
    let rejected = cli.push(&local, &remote_url, "main", false);
    match rejected {
        Err(GitCliError::PushRejected(_)) => {}
        other => panic!("expected PushRejected without force, got {other:?}"),
    }
    assert_eq!(remote_oid(&remote, "main"), upstream_oid);

    cli.push(&local, &remote_url, "main", true)
        .expect("force push should rewrite the remote branch");
    assert_eq!(remote_oid(&remote, "main"), local_oid);
    assert_eq!(head_oid(&local), local_oid);
    assert_eq!(read_file(&local, "file.txt"), "local\n");
}

#[test]
fn idle_abort_on_a_linked_worktree_is_a_noop() {
    let td = TempDir::new().unwrap();
    let (repo, worktree) = setup_conflict_worktree(&td);
    let cli = GitCli::new();
    let worktree_oid = head_oid(&worktree);
    let main_oid = head_oid(&repo);

    cli.abort_merge(&worktree).unwrap();
    cli.abort_cherry_pick(&worktree).unwrap();
    cli.abort_revert(&worktree).unwrap();

    assert!(!cli.is_merge_in_progress(&worktree).unwrap());
    assert!(!cli.is_cherry_pick_in_progress(&worktree).unwrap());
    assert!(!cli.is_revert_in_progress(&worktree).unwrap());
    assert_eq!(head_oid(&worktree), worktree_oid);
    assert_eq!(read_file(&worktree, "tracked.txt"), "from feature\n");
    assert_eq!(head_oid(&repo), main_oid);
    assert_eq!(read_file(&repo, "tracked.txt"), "from main\n");
}

#[test]
fn abort_merge_on_a_linked_worktree_restores_feature_files() {
    let td = TempDir::new().unwrap();
    let (repo, worktree) = setup_conflict_worktree(&td);
    let cli = GitCli::new();
    let worktree_oid = head_oid(&worktree);
    let main_oid = head_oid(&repo);

    git_allow_fail(&worktree, &["merge", "main"]);
    assert!(cli.is_merge_in_progress(&worktree).unwrap());
    assert!(
        cli.get_conflicted_files(&worktree)
            .unwrap()
            .iter()
            .any(|path| path == "tracked.txt")
    );
    assert!(!cli.is_merge_in_progress(&repo).unwrap());

    cli.abort_merge(&worktree).unwrap();

    assert!(!cli.is_merge_in_progress(&worktree).unwrap());
    assert!(cli.get_conflicted_files(&worktree).unwrap().is_empty());
    assert_eq!(head_oid(&worktree), worktree_oid);
    assert_eq!(read_file(&worktree, "tracked.txt"), "from feature\n");
    assert_eq!(head_oid(&repo), main_oid);
    assert_eq!(read_file(&repo, "tracked.txt"), "from main\n");
    assert_eq!(
        git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
}

#[test]
fn abort_cherry_pick_on_a_linked_worktree_restores_feature_files() {
    let td = TempDir::new().unwrap();
    let (repo, worktree) = setup_conflict_worktree(&td);
    let cli = GitCli::new();
    let worktree_oid = head_oid(&worktree);
    let main_oid = head_oid(&repo);
    let main_commit = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();

    git_allow_fail(&worktree, &["cherry-pick", &main_commit]);
    assert!(cli.is_cherry_pick_in_progress(&worktree).unwrap());
    assert!(!cli.is_cherry_pick_in_progress(&repo).unwrap());

    cli.abort_cherry_pick(&worktree).unwrap();

    assert!(!cli.is_cherry_pick_in_progress(&worktree).unwrap());
    assert!(cli.get_conflicted_files(&worktree).unwrap().is_empty());
    assert_eq!(head_oid(&worktree), worktree_oid);
    assert_eq!(read_file(&worktree, "tracked.txt"), "from feature\n");
    assert_eq!(head_oid(&repo), main_oid);
    assert_eq!(read_file(&repo, "tracked.txt"), "from main\n");
}

#[test]
fn abort_revert_on_a_linked_worktree_restores_feature_files() {
    let td = TempDir::new().unwrap();
    let repo = td.path().join("repo");
    let worktree = td.path().join("wt-feature");
    GitService::new()
        .initialize_repo_with_main_branch(&repo)
        .unwrap();
    configure_repo(&repo);
    write_file(&repo, "tracked.txt", "base\n");
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "initial"]);
    git(&repo, &["branch", "feature"]);
    GitCli::new()
        .worktree_add(&repo, &worktree, "feature", false)
        .unwrap();
    configure_repo(&worktree);

    write_file(&worktree, "tracked.txt", "second\n");
    git(&worktree, &["commit", "-am", "second"]);
    let second = head_oid(&worktree);
    write_file(&worktree, "tracked.txt", "third\n");
    git(&worktree, &["commit", "-am", "third"]);
    let third = head_oid(&worktree);
    let main_oid = head_oid(&repo);

    git_allow_fail(&worktree, &["revert", "--no-edit", &second]);
    let cli = GitCli::new();
    assert!(cli.is_revert_in_progress(&worktree).unwrap());
    assert!(!cli.is_revert_in_progress(&repo).unwrap());

    cli.abort_revert(&worktree).unwrap();

    assert!(!cli.is_revert_in_progress(&worktree).unwrap());
    assert!(cli.get_conflicted_files(&worktree).unwrap().is_empty());
    assert_eq!(head_oid(&worktree), third);
    assert_eq!(read_file(&worktree, "tracked.txt"), "third\n");
    assert_eq!(head_oid(&repo), main_oid);
    assert_eq!(read_file(&repo, "tracked.txt"), "base\n");
}

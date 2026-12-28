use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git::{Commit, GitCli, GitCliError, GitService};
use git2::Repository;
use tempfile::TempDir;
use utils::diff::DiffChangeKind;

fn write_file<P: AsRef<Path>>(base: P, rel: &str, content: &str) {
    let path = base.as_ref().join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
}

fn configure_user(repo_path: &Path) {
    let repo = Repository::open(repo_path).unwrap();
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "Test User").unwrap();
    cfg.set_str("user.email", "test@example.com").unwrap();
}

fn commit_all(repo_path: &Path, message: &str) {
    let repo = Repository::open(repo_path).unwrap();
    let mut index = repo.index().unwrap();
    index
        .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = repo.signature().unwrap();
    let parent = repo.head().unwrap().peel_to_commit().unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &[&parent])
        .unwrap();
}

fn head_commit(repo_path: &Path) -> Commit {
    let repo = Repository::open(repo_path).unwrap();
    Commit::new(repo.head().unwrap().target().unwrap())
}

fn head_oid(repo_path: &Path) -> String {
    let repo = Repository::open(repo_path).unwrap();
    repo.head().unwrap().target().unwrap().to_string()
}

fn init_repo(root: &TempDir) -> PathBuf {
    let path = root.path().join("repo");
    GitService::new()
        .initialize_repo_with_main_branch(&path)
        .unwrap();
    configure_user(&path);
    path
}

fn seed_tracked_files(repo_path: &Path) -> Commit {
    write_file(repo_path, "tracked.txt", "base\n");
    write_file(repo_path, "other.txt", "keep\n");
    commit_all(repo_path, "seed tracked files");
    head_commit(repo_path)
}

fn diff_paths(repo_path: &Path, base: &Commit, filter: Option<&[&str]>) -> Vec<String> {
    let mut paths: Vec<String> = GitService::new()
        .get_diffs(repo_path, base, filter)
        .unwrap()
        .into_iter()
        .map(|diff| {
            diff.new_path
                .or(diff.old_path)
                .expect("diff entry should name a path")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn clean_worktree_diff_against_head_is_empty() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    let base = seed_tracked_files(&repo_path);

    let diffs = GitService::new()
        .get_diffs(&repo_path, &base, None)
        .unwrap();
    assert!(diffs.is_empty());
    assert!(
        GitService::new()
            .get_diff_file_paths(&repo_path, &base)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn worktree_diff_reports_add_modify_delete_rename_and_spaced_path() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    write_file(&repo_path, "gone.txt", "remove me\n");
    commit_all(&repo_path, "add file that will be deleted");
    let base = head_commit(&repo_path);

    write_file(&repo_path, "tracked.txt", "changed\n");
    write_file(&repo_path, "added.txt", "new\n");
    write_file(&repo_path, "file with space.txt", "spaced\n");
    fs::remove_file(repo_path.join("gone.txt")).unwrap();
    GitCli::new()
        .git(&repo_path, ["mv", "other.txt", "renamed.txt"])
        .unwrap();

    let diffs = GitService::new()
        .get_diffs(&repo_path, &base, None)
        .unwrap();

    let added = diffs
        .iter()
        .find(|diff| diff.new_path.as_deref() == Some("added.txt"))
        .expect("untracked file should appear as added");
    assert!(matches!(added.change, DiffChangeKind::Added));
    assert_eq!(added.old_path, None);

    let spaced = diffs
        .iter()
        .find(|diff| diff.new_path.as_deref() == Some("file with space.txt"))
        .expect("path with a space should stay one entry");
    assert!(matches!(spaced.change, DiffChangeKind::Added));

    let modified = diffs
        .iter()
        .find(|diff| diff.new_path.as_deref() == Some("tracked.txt"))
        .expect("edited file should appear as modified");
    assert!(matches!(modified.change, DiffChangeKind::Modified));
    assert_eq!(modified.old_path.as_deref(), Some("tracked.txt"));

    let deleted = diffs
        .iter()
        .find(|diff| diff.old_path.as_deref() == Some("gone.txt"))
        .expect("removed file should appear as deleted");
    assert!(matches!(deleted.change, DiffChangeKind::Deleted));
    assert_eq!(deleted.new_path, None);

    let renamed = diffs
        .iter()
        .find(|diff| diff.new_path.as_deref() == Some("renamed.txt"))
        .expect("rename should keep the new path");
    assert!(matches!(renamed.change, DiffChangeKind::Renamed));
    assert_eq!(renamed.old_path.as_deref(), Some("other.txt"));

    let paths = GitService::new()
        .get_diff_file_paths(&repo_path, &base)
        .unwrap();
    assert!(paths.contains("added.txt"));
    assert!(paths.contains("tracked.txt"));
    assert!(paths.contains("gone.txt"));
    assert!(paths.contains("renamed.txt"));
    assert!(paths.contains("file with space.txt"));
    assert!(!paths.contains("other.txt"));
}

#[test]
fn path_filter_limits_reported_files_and_ignores_blank_entries() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    let base = seed_tracked_files(&repo_path);
    write_file(&repo_path, "tracked.txt", "changed\n");
    write_file(&repo_path, "added.txt", "new\n");
    write_file(&repo_path, "file with space.txt", "spaced\n");

    assert_eq!(
        diff_paths(&repo_path, &base, Some(&["tracked.txt"])),
        vec!["tracked.txt".to_string()]
    );
    assert_eq!(
        diff_paths(&repo_path, &base, Some(&["file with space.txt"])),
        vec!["file with space.txt".to_string()]
    );
    assert!(diff_paths(&repo_path, &base, Some(&["missing.txt"])).is_empty());

    let blank_filtered = diff_paths(&repo_path, &base, Some(&["", "  "]));
    let unfiltered = diff_paths(&repo_path, &base, None);
    assert_eq!(blank_filtered, unfiltered);
    assert!(unfiltered.contains(&"tracked.txt".to_string()));
    assert!(unfiltered.contains(&"added.txt".to_string()));
}

#[test]
fn untracked_node_modules_is_omitted_from_the_diff() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    let base = seed_tracked_files(&repo_path);
    write_file(&repo_path, "visible.txt", "keep\n");
    write_file(&repo_path, "node_modules/pkg/index.js", "skip\n");

    let paths = diff_paths(&repo_path, &base, None);
    assert_eq!(paths, vec!["visible.txt".to_string()]);
}

#[test]
fn diff_against_base_does_not_stage_worktree_changes() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    let base = seed_tracked_files(&repo_path);
    write_file(&repo_path, "tracked.txt", "changed\n");
    write_file(&repo_path, "added.txt", "new\n");

    let git = GitCli::new();
    assert!(!git.has_staged_changes(&repo_path).unwrap());

    let diffs = GitService::new()
        .get_diffs(&repo_path, &base, None)
        .unwrap();
    assert_eq!(diffs.len(), 2);
    assert!(!git.has_staged_changes(&repo_path).unwrap());

    let status = git.get_worktree_status(&repo_path).unwrap();
    assert_eq!(status.untracked, 1);
    assert_eq!(status.uncommitted_tracked, 1);
}

#[test]
fn clean_worktree_still_reports_commits_after_the_base() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    let base = seed_tracked_files(&repo_path);
    write_file(&repo_path, "later.txt", "committed later\n");
    commit_all(&repo_path, "advance past base");

    assert_eq!(
        diff_paths(&repo_path, &base, None),
        vec!["later.txt".to_string()]
    );
    let later = GitService::new()
        .get_diffs(&repo_path, &base, None)
        .unwrap();
    let added = later
        .iter()
        .find(|diff| diff.new_path.as_deref() == Some("later.txt"))
        .expect("commit after the base should appear");
    assert!(matches!(added.change, DiffChangeKind::Added));
}

#[test]
fn remote_branch_exists_only_after_it_is_pushed() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let remote = root.path().join("remote.git");
    GitCli::new()
        .git(
            root.path(),
            [
                "clone",
                "--bare",
                repo_path.to_str().unwrap(),
                remote.to_str().unwrap(),
            ],
        )
        .unwrap();

    let git = GitCli::new();
    let remote_url = remote.to_str().unwrap();
    assert!(
        git.check_remote_branch_exists(&repo_path, remote_url, "main")
            .unwrap()
    );
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "task")
            .unwrap()
    );

    git.git(&repo_path, ["branch", "task"]).unwrap();
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "task")
            .unwrap()
    );

    git.git(&repo_path, ["push", remote_url, "task:refs/heads/task"])
        .unwrap();
    assert!(
        git.check_remote_branch_exists(&repo_path, remote_url, "task")
            .unwrap()
    );
}

#[test]
fn remote_branch_lookup_is_exact_and_ignores_tags() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();
    git.git(&repo_path, ["branch", "feature"]).unwrap();
    git.git(&repo_path, ["tag", "v1"]).unwrap();

    let remote = root.path().join("remote.git");
    git.git(
        root.path(),
        [
            "clone",
            "--bare",
            repo_path.to_str().unwrap(),
            remote.to_str().unwrap(),
        ],
    )
    .unwrap();
    let remote_url = remote.to_str().unwrap();

    assert!(
        git.check_remote_branch_exists(&repo_path, remote_url, "feature")
            .unwrap()
    );
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "feat")
            .unwrap()
    );
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "v1")
            .unwrap()
    );
}

#[test]
fn remote_slash_branch_lookup_does_not_match_a_prefix() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let git = GitCli::new();
    git.git(&repo_path, ["branch", "feature/foo"]).unwrap();
    git.git(&repo_path, ["branch", "feature/foobar"]).unwrap();

    let remote = root.path().join("remote.git");
    git.git(
        root.path(),
        [
            "clone",
            "--bare",
            repo_path.to_str().unwrap(),
            remote.to_str().unwrap(),
        ],
    )
    .unwrap();
    let remote_url = remote.to_str().unwrap();

    assert!(
        git.check_remote_branch_exists(&repo_path, remote_url, "feature/foo")
            .unwrap()
    );
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "feature/fo")
            .unwrap()
    );
    assert!(
        !git.check_remote_branch_exists(&repo_path, remote_url, "feature")
            .unwrap()
    );
}

#[test]
fn missing_remote_url_is_an_error() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let missing = root.path().join("does-not-exist.git");

    let err = GitCli::new()
        .check_remote_branch_exists(&repo_path, missing.to_str().unwrap(), "main")
        .unwrap_err();
    assert!(matches!(err, GitCliError::CommandFailed(_)));
}

#[test]
fn merge_base_returns_the_shared_ancestor() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let fork = head_oid(&repo_path);
    let git = GitCli::new();

    git.git(&repo_path, ["checkout", "-b", "task"]).unwrap();
    write_file(&repo_path, "task.txt", "task\n");
    commit_all(&repo_path, "task commit");

    git.git(&repo_path, ["checkout", "main"]).unwrap();
    write_file(&repo_path, "main.txt", "main\n");
    commit_all(&repo_path, "main commit");

    assert_eq!(git.merge_base(&repo_path, "main", "task").unwrap(), fork);
    assert_eq!(
        git.merge_base(&repo_path, "main", "main").unwrap(),
        head_oid(&repo_path)
    );
}

#[test]
fn merge_base_falls_back_when_fork_point_has_no_reflog() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);
    let fork = head_oid(&repo_path);
    let git = GitCli::new();

    git.git(&repo_path, ["checkout", "-b", "task"]).unwrap();
    write_file(&repo_path, "task.txt", "task\n");
    commit_all(&repo_path, "task commit");
    git.git(&repo_path, ["checkout", "main"]).unwrap();
    write_file(&repo_path, "main.txt", "main\n");
    commit_all(&repo_path, "main commit");

    git.git(&repo_path, ["reflog", "expire", "--expire=now", "--all"])
        .unwrap();
    assert!(
        git.git(&repo_path, ["merge-base", "--fork-point", "main", "task"])
            .is_err()
    );
    assert_eq!(git.merge_base(&repo_path, "main", "task").unwrap(), fork);
}

#[test]
fn merge_base_missing_ref_is_an_error() {
    let root = TempDir::new().unwrap();
    let repo_path = init_repo(&root);
    seed_tracked_files(&repo_path);

    let err = GitCli::new()
        .merge_base(&repo_path, "main", "missing")
        .unwrap_err();
    assert!(matches!(err, GitCliError::CommandFailed(_)));
}

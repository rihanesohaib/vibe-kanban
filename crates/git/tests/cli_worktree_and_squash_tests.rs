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

fn seed_tracked_file(repo_path: &Path) {
    write_file(repo_path, "keep.txt", "keep\n");
    let git = GitCli::new();
    git.git(repo_path, ["add", "keep.txt"]).unwrap();
    git.commit(repo_path, "seed").unwrap();
}

fn current_branch(path: &Path) -> String {
    GitCli::new()
        .git(path, ["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap()
        .trim()
        .to_string()
}

fn rev_parse(path: &Path, rev: &str) -> String {
    GitCli::new()
        .git(path, ["rev-parse", rev])
        .unwrap()
        .trim()
        .to_string()
}

fn head_message(path: &Path) -> String {
    let repo = Repository::open(path).unwrap();
    repo.head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .message()
        .unwrap()
        .trim()
        .to_string()
}

fn parent_count(path: &Path) -> usize {
    let repo = Repository::open(path).unwrap();
    repo.head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .parent_count()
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

fn worktree_paths(repo_path: &Path) -> Vec<PathBuf> {
    let listed = GitCli::new()
        .git(repo_path, ["worktree", "list", "--porcelain"])
        .unwrap();
    listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|path| PathBuf::from(path).canonicalize().unwrap())
        .collect()
}

fn create_branch(repo_path: &Path, name: &str) {
    GitCli::new().git(repo_path, ["branch", name]).unwrap();
}

#[test]
fn worktree_add_checks_out_an_existing_branch() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let worktree_path = td.path().join("wt feature");
    let git = GitCli::new();

    git.worktree_add(&repo_path, &worktree_path, "feature", false)
        .unwrap();

    assert_eq!(current_branch(&worktree_path), "feature");
    assert_eq!(current_branch(&repo_path), "main");
    assert_eq!(
        fs::read_to_string(worktree_path.join("keep.txt")).unwrap(),
        "keep\n"
    );
    let listed = worktree_paths(&repo_path);
    assert!(listed.contains(&repo_path.canonicalize().unwrap()));
    assert!(listed.contains(&worktree_path.canonicalize().unwrap()));
}

#[test]
fn worktree_add_rejects_a_branch_already_checked_out_or_a_nonempty_destination() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    create_branch(&repo_path, "other");
    let first = td.path().join("wt-feature");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &first, "feature", false)
        .unwrap();

    let duplicate = git
        .worktree_add(
            &repo_path,
            &td.path().join("wt-feature-2"),
            "feature",
            false,
        )
        .unwrap_err();
    let duplicate_msg = command_failed_message(duplicate).to_ascii_lowercase();
    assert!(
        duplicate_msg.contains("already used by worktree")
            || duplicate_msg.contains("already checked out"),
        "unexpected duplicate worktree error: {duplicate_msg}"
    );
    assert!(first.join("keep.txt").exists());

    let occupied = td.path().join("occupied");
    write_file(&occupied, "blocker.txt", "nope\n");
    let nonempty = git
        .worktree_add(&repo_path, &occupied, "other", false)
        .unwrap_err();
    let nonempty_msg = command_failed_message(nonempty).to_ascii_lowercase();
    assert!(
        nonempty_msg.contains("already exists"),
        "unexpected nonempty destination error: {nonempty_msg}"
    );
    assert!(!branch_exists(&repo_path, "missing"));
    let missing_branch = git
        .worktree_add(&repo_path, &td.path().join("wt-missing"), "missing", false)
        .unwrap_err();
    command_failed_message(missing_branch);
}

#[test]
fn worktree_remove_deletes_a_clean_linked_worktree_and_keeps_the_branch() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let worktree_path = td.path().join("wt-feature");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &worktree_path, "feature", false)
        .unwrap();

    git.worktree_remove(&repo_path, &worktree_path, false)
        .unwrap();

    assert!(!worktree_path.exists());
    assert!(branch_exists(&repo_path, "feature"));
    assert_eq!(current_branch(&repo_path), "main");
    assert_eq!(
        worktree_paths(&repo_path),
        vec![repo_path.canonicalize().unwrap()]
    );

    let missing = git
        .worktree_remove(&repo_path, &td.path().join("missing"), false)
        .unwrap_err();
    command_failed_message(missing);

    let main = git
        .worktree_remove(&repo_path, &repo_path, false)
        .unwrap_err();
    let main_msg = command_failed_message(main).to_ascii_lowercase();
    assert!(
        main_msg.contains("main working tree") || main_msg.contains("main worktree"),
        "unexpected main worktree error: {main_msg}"
    );
    assert!(repo_path.join("keep.txt").exists());
}

#[test]
fn worktree_remove_refuses_dirty_or_untracked_files_unless_forced() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let dirty = td.path().join("wt-dirty");
    let untracked = td.path().join("wt-untracked");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &dirty, "feature", false)
        .unwrap();
    write_file(&dirty, "keep.txt", "dirty\n");

    let dirty_err = git.worktree_remove(&repo_path, &dirty, false).unwrap_err();
    let dirty_msg = command_failed_message(dirty_err).to_ascii_lowercase();
    assert!(
        dirty_msg.contains("modified or untracked") || dirty_msg.contains("force"),
        "unexpected dirty remove error: {dirty_msg}"
    );
    assert_eq!(
        fs::read_to_string(dirty.join("keep.txt")).unwrap(),
        "dirty\n"
    );

    git.worktree_remove(&repo_path, &dirty, true).unwrap();
    assert!(!dirty.exists());

    git.worktree_add(&repo_path, &untracked, "feature", false)
        .unwrap();
    write_file(&untracked, "scratch.txt", "scratch\n");
    let untracked_err = git
        .worktree_remove(&repo_path, &untracked, false)
        .unwrap_err();
    command_failed_message(untracked_err);
    assert!(untracked.join("scratch.txt").exists());

    git.worktree_remove(&repo_path, &untracked, true).unwrap();
    assert!(!untracked.exists());
    assert!(branch_exists(&repo_path, "feature"));
}

#[test]
fn worktree_move_relocates_a_linked_worktree_and_keeps_dirty_files() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let old_path = td.path().join("wt-feature");
    let new_path = td.path().join("wt moved");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &old_path, "feature", false)
        .unwrap();
    write_file(&old_path, "keep.txt", "dirty move\n");

    git.worktree_move(&repo_path, &old_path, &new_path).unwrap();

    assert!(!old_path.exists());
    assert_eq!(current_branch(&new_path), "feature");
    assert_eq!(
        fs::read_to_string(new_path.join("keep.txt")).unwrap(),
        "dirty move\n"
    );
    let listed = worktree_paths(&repo_path);
    assert!(listed.contains(&new_path.canonicalize().unwrap()));
    assert!(!listed.contains(&old_path));

    let blocker = td.path().join("blocker.txt");
    fs::write(&blocker, "taken\n").unwrap();
    let collision = git
        .worktree_move(&repo_path, &new_path, &blocker)
        .unwrap_err();
    command_failed_message(collision);
    assert!(new_path.join("keep.txt").exists());
    assert_eq!(fs::read_to_string(&blocker).unwrap(), "taken\n");
}

#[test]
fn worktree_prune_drops_metadata_for_a_missing_worktree() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let worktree_path = td.path().join("wt-feature");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &worktree_path, "feature", false)
        .unwrap();

    git.worktree_prune(&repo_path).unwrap();
    assert!(worktree_path.join("keep.txt").exists());

    fs::remove_dir_all(&worktree_path).unwrap();
    let before_prune = git
        .worktree_add(&repo_path, &td.path().join("wt-again"), "feature", false)
        .unwrap_err();
    command_failed_message(before_prune);

    git.worktree_prune(&repo_path).unwrap();
    assert_eq!(
        worktree_paths(&repo_path),
        vec![repo_path.canonicalize().unwrap()]
    );

    let replacement = td.path().join("wt-again");
    git.worktree_add(&repo_path, &replacement, "feature", false)
        .unwrap();
    assert_eq!(current_branch(&replacement), "feature");
}

#[test]
fn merge_squash_commit_writes_one_parent_on_the_base_branch() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    let git = GitCli::new();
    git.git(&repo_path, ["checkout", "-b", "feature"]).unwrap();
    write_file(&repo_path, "feat.txt", "one\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "feat one").unwrap();
    write_file(&repo_path, "feat2.txt", "two\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "feat two").unwrap();
    let feature_sha = rev_parse(&repo_path, "feature");
    let base_before = rev_parse(&repo_path, "main");

    let sha = git
        .merge_squash_commit(&repo_path, "main", "feature", "squash feature")
        .unwrap();

    assert_eq!(sha, rev_parse(&repo_path, "HEAD"));
    assert_eq!(current_branch(&repo_path), "main");
    assert_eq!(head_message(&repo_path), "squash feature");
    assert_eq!(parent_count(&repo_path), 1);
    assert_eq!(rev_parse(&repo_path, "HEAD^"), base_before);
    assert_eq!(rev_parse(&repo_path, "feature"), feature_sha);
    assert_eq!(
        fs::read_to_string(repo_path.join("feat.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(
        fs::read_to_string(repo_path.join("feat2.txt")).unwrap(),
        "two\n"
    );
}

#[test]
fn merge_squash_commit_fails_when_there_is_nothing_new_to_commit() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let git = GitCli::new();
    let before = rev_parse(&repo_path, "HEAD");

    let err = git
        .merge_squash_commit(&repo_path, "main", "feature", "empty squash")
        .unwrap_err();
    let msg = command_failed_message(err).to_ascii_lowercase();
    assert!(
        msg.contains("nothing to commit")
            || msg.contains("nothing added to commit")
            || msg.contains("no changes added to commit"),
        "unexpected empty squash error: {msg}"
    );
    assert_eq!(rev_parse(&repo_path, "HEAD"), before);
    assert_eq!(head_message(&repo_path), "seed");
}

#[test]
fn merge_squash_commit_conflict_leaves_head_unchanged() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    let git = GitCli::new();
    git.git(&repo_path, ["checkout", "-b", "feature"]).unwrap();
    write_file(&repo_path, "keep.txt", "feature keep\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "feature edit").unwrap();
    git.git(&repo_path, ["checkout", "main"]).unwrap();
    write_file(&repo_path, "keep.txt", "main keep\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "main edit").unwrap();
    let before = rev_parse(&repo_path, "HEAD");

    let err = git
        .merge_squash_commit(&repo_path, "main", "feature", "conflict squash")
        .unwrap_err();
    command_failed_message(err);

    assert_eq!(rev_parse(&repo_path, "HEAD"), before);
    assert_eq!(head_message(&repo_path), "main edit");
    assert_eq!(
        git.get_conflicted_files(&repo_path).unwrap(),
        vec!["keep.txt".to_string()]
    );
}

#[test]
fn merge_squash_commit_refuses_to_overwrite_local_base_edits() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    let git = GitCli::new();
    git.git(&repo_path, ["checkout", "-b", "feature"]).unwrap();
    write_file(&repo_path, "keep.txt", "feature keep\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "feature edit").unwrap();
    git.git(&repo_path, ["checkout", "main"]).unwrap();
    write_file(&repo_path, "keep.txt", "local edit\n");
    let before = rev_parse(&repo_path, "HEAD");

    let err = git
        .merge_squash_commit(&repo_path, "main", "feature", "dirty squash")
        .unwrap_err();
    let msg = command_failed_message(err).to_ascii_lowercase();
    assert!(
        msg.contains("would be overwritten") || msg.contains("local changes"),
        "unexpected dirty squash error: {msg}"
    );
    assert_eq!(rev_parse(&repo_path, "HEAD"), before);
    assert_eq!(
        fs::read_to_string(repo_path.join("keep.txt")).unwrap(),
        "local edit\n"
    );
}

#[test]
fn update_ref_moves_a_branch_and_rejects_an_invalid_sha() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td);
    seed_tracked_file(&repo_path);
    create_branch(&repo_path, "feature");
    let worktree_path = td.path().join("wt-feature");
    let git = GitCli::new();
    git.worktree_add(&repo_path, &worktree_path, "feature", false)
        .unwrap();
    write_file(&worktree_path, "dirty.txt", "unstaged\n");

    write_file(&repo_path, "main.txt", "main\n");
    git.add_all(&repo_path).unwrap();
    git.commit(&repo_path, "main advance").unwrap();
    let main_sha = rev_parse(&repo_path, "main");
    let feature_before = rev_parse(&repo_path, "feature");
    assert_ne!(main_sha, feature_before);

    git.update_ref(&repo_path, "refs/heads/feature", &main_sha)
        .unwrap();
    assert_eq!(rev_parse(&repo_path, "feature"), main_sha);
    assert_eq!(
        fs::read_to_string(worktree_path.join("dirty.txt")).unwrap(),
        "unstaged\n"
    );
    assert_eq!(
        fs::read_to_string(worktree_path.join("keep.txt")).unwrap(),
        "keep\n"
    );

    let bad = git
        .update_ref(&repo_path, "refs/heads/feature", "notasha")
        .unwrap_err();
    command_failed_message(bad);
    assert_eq!(rev_parse(&repo_path, "feature"), main_sha);
}

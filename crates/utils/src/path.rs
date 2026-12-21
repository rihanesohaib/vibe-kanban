use std::path::{Path, PathBuf};

/// Directory name for storing attachments in worktrees
pub const VIBE_ATTACHMENTS_DIR: &str = ".vibe-attachments";

/// Directories that should always be skipped regardless of gitignore.
/// .git is not in .gitignore but should never be watched.
pub const ALWAYS_SKIP_DIRS: &[&str] = &[".git", "node_modules"];

/// Convert absolute paths to relative paths based on worktree path
/// This is a robust implementation that handles symlinks and edge cases
pub fn make_path_relative(path: &str, worktree_path: &str) -> String {
    tracing::trace!("Making path relative: {} -> {}", path, worktree_path);

    let path_obj = normalize_macos_private_alias(Path::new(&path));
    let worktree_path_obj = normalize_macos_private_alias(Path::new(worktree_path));

    // If path is already relative, return as is
    if path_obj.is_relative() {
        return path.to_string();
    }

    if let Ok(relative_path) = path_obj.strip_prefix(&worktree_path_obj) {
        let result = relative_path.to_string_lossy().to_string();
        tracing::trace!("Successfully made relative: '{}' -> '{}'", path, result);
        if result.is_empty() {
            return ".".to_string();
        }
        return result;
    }

    if !path_obj.exists() || !worktree_path_obj.exists() {
        return path.to_string();
    }

    // canonicalize may fail if paths don't exist
    let canonical_path = std::fs::canonicalize(&path_obj);
    let canonical_worktree = std::fs::canonicalize(&worktree_path_obj);

    match (canonical_path, canonical_worktree) {
        (Ok(canon_path), Ok(canon_worktree)) => {
            tracing::debug!(
                "Trying canonical path resolution: '{}' -> '{}', '{}' -> '{}'",
                path,
                canon_path.display(),
                worktree_path,
                canon_worktree.display()
            );

            match canon_path.strip_prefix(&canon_worktree) {
                Ok(relative_path) => {
                    let result = relative_path.to_string_lossy().to_string();
                    tracing::debug!(
                        "Successfully made relative with canonical paths: '{}' -> '{}'",
                        path,
                        result
                    );
                    if result.is_empty() {
                        return ".".to_string();
                    }
                    result
                }
                Err(e) => {
                    tracing::debug!(
                        "Failed to make canonical path relative: '{}' relative to '{}', error: {}, returning original",
                        canon_path.display(),
                        canon_worktree.display(),
                        e
                    );
                    path.to_string()
                }
            }
        }
        _ => {
            tracing::debug!(
                "Could not canonicalize paths (paths may not exist): '{}', '{}', returning original",
                path,
                worktree_path
            );
            path.to_string()
        }
    }
}

/// Normalize macOS prefix /private/var/ and /private/tmp/ to their public aliases without resolving paths.
/// This allows prefix normalization to work when the full paths don't exist.
pub fn normalize_macos_private_alias<P: AsRef<Path>>(p: P) -> PathBuf {
    let p = p.as_ref();
    if cfg!(target_os = "macos")
        && let Some(s) = p.to_str()
    {
        if s == "/private/var" {
            return PathBuf::from("/var");
        }
        if let Some(rest) = s.strip_prefix("/private/var/") {
            return PathBuf::from(format!("/var/{rest}"));
        }
        if s == "/private/tmp" {
            return PathBuf::from("/tmp");
        }
        if let Some(rest) = s.strip_prefix("/private/tmp/") {
            return PathBuf::from(format!("/tmp/{rest}"));
        }
    }
    p.to_path_buf()
}

pub fn get_vibe_kanban_temp_dir() -> std::path::PathBuf {
    let dir_name = if cfg!(debug_assertions) {
        "vibe-kanban-dev"
    } else {
        "vibe-kanban"
    };

    if cfg!(target_os = "macos") {
        // macOS already uses /var/folders/... which is persistent storage
        std::env::temp_dir().join(dir_name)
    } else if cfg!(target_os = "linux") {
        // Linux: use /var/tmp instead of /tmp to avoid RAM usage
        std::path::PathBuf::from("/var/tmp").join(dir_name)
    } else {
        // Windows and other platforms: use temp dir with vibe-kanban subdirectory
        std::env::temp_dir().join(dir_name)
    }
}

/// Expand leading ~ to user's home directory.
pub fn expand_tilde(path_str: &str) -> std::path::PathBuf {
    shellexpand::tilde(path_str).as_ref().into()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn path_str(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn relative_path_is_returned_unchanged() {
        assert_eq!(
            make_path_relative("src/main.rs", "/tmp/test-worktree"),
            "src/main.rs"
        );
        assert_eq!(
            make_path_relative("../outside.rs", "/tmp/test-worktree"),
            "../outside.rs"
        );
    }

    #[test]
    fn absolute_child_becomes_relative_even_when_missing() {
        let test_worktree = "/tmp/test-worktree";
        let absolute_path = format!("{test_worktree}/src/main.rs");
        assert_eq!(
            make_path_relative(&absolute_path, test_worktree),
            "src/main.rs"
        );
    }

    #[test]
    fn worktree_path_itself_becomes_dot() {
        let dir = TempDir::new().unwrap();
        let worktree = path_str(dir.path());
        assert_eq!(make_path_relative(&worktree, &worktree), ".");
        assert_eq!(make_path_relative(&format!("{worktree}/"), &worktree), ".");
        assert_eq!(make_path_relative(&worktree, &format!("{worktree}/")), ".");
    }

    #[test]
    fn trailing_slash_on_worktree_still_strips_child() {
        let dir = TempDir::new().unwrap();
        let child = dir.path().join("src").join("main.rs");
        fs::create_dir_all(child.parent().unwrap()).unwrap();
        fs::write(&child, "fn main() {}\n").unwrap();

        let worktree = path_str(dir.path());
        assert_eq!(
            make_path_relative(&path_str(&child), &format!("{worktree}/")),
            "src/main.rs"
        );
    }

    #[test]
    fn sibling_prefix_is_not_treated_as_inside_worktree() {
        let dir = TempDir::new().unwrap();
        let worktree = dir.path().join("work");
        let sibling = dir.path().join("work-extra");
        fs::create_dir_all(&worktree).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let sibling_file = sibling.join("file.rs");
        fs::write(&sibling_file, "").unwrap();

        let sibling_file_str = path_str(&sibling_file);
        assert_eq!(
            make_path_relative(&sibling_file_str, &path_str(&worktree)),
            sibling_file_str
        );
    }

    #[test]
    fn missing_path_outside_worktree_stays_absolute() {
        assert_eq!(
            make_path_relative("/other/path/file.js", "/tmp/test-worktree"),
            "/other/path/file.js"
        );
        assert_eq!(
            make_path_relative("/no/such/outside/file.js", "/tmp/test-worktree"),
            "/no/such/outside/file.js"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_worktree_and_real_child_become_relative() {
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        let child = real.join("src").join("main.rs");
        fs::create_dir_all(child.parent().unwrap()).unwrap();
        fs::write(&child, "fn main() {}\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert_eq!(
            make_path_relative(&path_str(&child), &path_str(&link)),
            "src/main.rs"
        );
        assert_eq!(
            make_path_relative(
                &path_str(&link.join("src").join("main.rs")),
                &path_str(&real)
            ),
            "src/main.rs"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_inside_worktree_keeps_the_link_path() {
        let dir = TempDir::new().unwrap();
        let worktree = dir.path().join("work");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&worktree).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let target = outside.join("secret.txt");
        fs::write(&target, "secret\n").unwrap();
        let link = worktree.join("alias.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert_eq!(
            make_path_relative(&path_str(&link), &path_str(&worktree)),
            "alias.txt"
        );
    }

    #[test]
    fn expand_tilde_rewrites_only_a_leading_home_prefix() {
        let home = std::env::var("HOME").expect("HOME must be set for this test");
        assert_eq!(expand_tilde("~"), PathBuf::from(&home));
        assert_eq!(
            expand_tilde("~/repos/app"),
            PathBuf::from(&home).join("repos/app")
        );
        assert_eq!(expand_tilde("/tmp/~/repos"), PathBuf::from("/tmp/~/repos"));
        assert_eq!(expand_tilde("foo/~/repos"), PathBuf::from("foo/~/repos"));
        assert_eq!(expand_tilde("repos/app"), PathBuf::from("repos/app"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_temp_dir_uses_var_tmp() {
        let dir = get_vibe_kanban_temp_dir();
        if cfg!(debug_assertions) {
            assert_eq!(dir, PathBuf::from("/var/tmp/vibe-kanban-dev"));
        } else {
            assert_eq!(dir, PathBuf::from("/var/tmp/vibe-kanban"));
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn private_alias_is_unchanged_off_macos() {
        assert_eq!(
            normalize_macos_private_alias("/private/var/folders/zz/work"),
            PathBuf::from("/private/var/folders/zz/work")
        );
        assert_eq!(
            normalize_macos_private_alias("/private/tmp/vk"),
            PathBuf::from("/private/tmp/vk")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_make_path_relative_macos_private_alias() {
        // Simulate a worktree under /var with a path reported under /private/var
        let worktree = "/var/folders/zz/abc123/T/vibe-kanban-dev/worktrees/vk-test";
        let path_under_private = format!(
            "/private/var{}/hello-world.txt",
            worktree.strip_prefix("/var").unwrap()
        );
        assert_eq!(
            make_path_relative(&path_under_private, worktree),
            "hello-world.txt"
        );

        // Also handle the inverse: worktree under /private and path under /var
        let worktree_private = format!("/private{worktree}");
        let path_under_var = format!("{worktree}/hello-world.txt");
        assert_eq!(
            make_path_relative(&path_under_var, &worktree_private),
            "hello-world.txt"
        );
    }
}

//! Owner-only file and directory helpers for files that may hold credentials.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// Creates `path` (and missing parents) with mode 0700 on Unix.
/// Existing directories keep their current permissions.
pub fn create_private_dir_all(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Atomically replaces `path` with `contents`.
///
/// The data is written to a fresh temporary file in the same directory that is
/// created with mode 0600 on Unix, synced, then renamed over the destination,
/// so readers never observe a partially written file and the result is never
/// group- or world-readable.
pub fn write_private_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let tmp = parent.join(format!(".{file_name}.{}.{nanos}.tmp", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let result = (|| {
        let mut file = opts.open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "private-fs-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn new_file_is_owner_only() {
        let dir = scratch_dir("new");
        let path = dir.join("config.json");
        write_private_atomic(&path, b"{}").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replacing_permissive_file_yields_owner_only() {
        let dir = scratch_dir("replace");
        let path = dir.join("config.json");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
        write_private_atomic(&path, b"new").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let leftovers: Vec<_> = fs::read_dir(&dir).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "temporary file must not be left behind");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn created_dir_is_owner_only() {
        let dir = scratch_dir("dir");
        let nested = dir.join("data");
        create_private_dir_all(&nested).unwrap();
        assert_eq!(mode(&nested), 0o700);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_directory_keeps_its_mode() {
        let dir = scratch_dir("keep-mode");
        let existing = dir.join("shared");
        fs::create_dir(&existing).unwrap();
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o755)).unwrap();

        create_private_dir_all(&existing).unwrap();
        assert_eq!(mode(&existing), 0o755);
        create_private_dir_all(&existing).unwrap();
        assert_eq!(mode(&existing), 0o755);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_intermediate_directories_are_owner_only() {
        let dir = scratch_dir("intermediate");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let nested = dir.join("a").join("b");

        create_private_dir_all(&nested).unwrap();

        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&dir.join("a")), 0o700);
        assert_eq!(mode(&nested), 0o700);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn path_with_no_file_name_is_rejected() {
        let parent = format!(
            "private-fs-no-name-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dotdot = std::path::PathBuf::from(&parent).join("..");
        let paths = [
            Path::new(""),
            Path::new("/"),
            Path::new("."),
            Path::new(".."),
            dotdot.as_path(),
        ];

        for path in paths {
            let err = write_private_atomic(path, b"token").unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{path:?} {err}");
            assert!(
                err.to_string().contains("path has no file name"),
                "{path:?} {err}"
            );
            assert!(!err.to_string().contains("token"), "{path:?} {err}");
        }

        assert!(
            !Path::new(&parent).exists(),
            "rejected path must not create {parent}"
        );
    }

    #[test]
    fn missing_parent_leaves_no_temp_file() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let pid = std::process::id();
        let rel_parent = std::path::PathBuf::from(format!("private-fs-absent-{pid}-{stamp}"));
        let _guard = CwdTempGuard {
            parent: rel_parent.clone(),
            pid,
            file_name: "secret.json",
        };
        let dest = rel_parent.join("secret.json");

        let err = write_private_atomic(&dest, b"token").unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound, "{err}");
        assert!(!err.to_string().contains("token"), "{err}");
        assert!(!rel_parent.exists(), "missing parent must not be created");
        let stray = stray_temp_files(Path::new("."), pid, "secret.json");
        assert!(
            stray.is_empty(),
            "temp file leaked into the working directory: {stray:?}"
        );

        let root = scratch_dir("missing-parent");
        let nested = root.join(format!("absent-{stamp}")).join("secret.json");
        let err = write_private_atomic(&nested, b"token").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound, "{err}");
        assert!(!err.to_string().contains("token"), "{err}");
        assert!(!nested.parent().unwrap().exists());
        assert!(dir_names(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_replace_removes_the_temp_file() {
        let dir = scratch_dir("dest-dir");
        let dest = dir.join("secret.json");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("keep.txt"), b"stay").unwrap();

        let err = write_private_atomic(&dest, b"token").unwrap_err();

        assert!(
            matches!(
                err.kind(),
                io::ErrorKind::IsADirectory | io::ErrorKind::DirectoryNotEmpty
            ),
            "{err}"
        );
        assert!(!err.to_string().contains("token"), "{err}");
        assert_eq!(fs::read(dest.join("keep.txt")).unwrap(), b"stay");
        assert_eq!(dir_names(&dir), vec!["secret.json".to_string()]);
        fs::remove_dir_all(dir).unwrap();
    }

    fn dir_names(path: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn stray_temp_files(dir: &Path, pid: u32, file_name: &str) -> Vec<String> {
        let prefix = format!(".{file_name}.{pid}.");
        dir_names(dir)
            .into_iter()
            .filter(|name| name.starts_with(&prefix) && name.ends_with(".tmp"))
            .collect()
    }

    struct CwdTempGuard {
        parent: std::path::PathBuf,
        pid: u32,
        file_name: &'static str,
    }

    impl Drop for CwdTempGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.parent);
            let prefix = format!(".{}.{}.", self.file_name, self.pid);
            if let Ok(entries) = fs::read_dir(".") {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let text = name.to_string_lossy();
                    if text.starts_with(&prefix) && text.ends_with(".tmp") {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}

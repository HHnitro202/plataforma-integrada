use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) struct Storage {
    pub root: PathBuf,
    directory: File,
}

impl Storage {
    pub fn open(path: PathBuf, site_root: Option<&str>) -> Result<Self> {
        Self::open_with_fixtures(path, site_root, std::path::absolute("fixtures")?)
    }

    fn open_with_fixtures(
        path: PathBuf,
        site_root: Option<&str>,
        fixtures: PathBuf,
    ) -> Result<Self> {
        let absolute = std::path::absolute(&path)?;
        let public = std::path::absolute("public")?;
        let sites = std::path::absolute(site_root.unwrap_or("target/site"))?;
        ensure!(
            !absolute.starts_with(&public) && !absolute.starts_with(&sites),
            "Managed storage must be outside served directories"
        );
        let fixtures = fixtures.canonicalize().unwrap_or(fixtures);
        ensure!(
            !overlap(&absolute, &fixtures)
                && !absolute
                    .ancestors()
                    .filter_map(|path| path.canonicalize().ok())
                    .any(|ancestor| ancestor.starts_with(&fixtures)),
            "Managed storage must be separate from project fixtures"
        );

        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&absolute)
            .context("Cannot provision managed storage directory")?;
        ensure!(
            !absolute.symlink_metadata()?.file_type().is_symlink(),
            "Managed storage directory must be a real directory"
        );
        let root = absolute.canonicalize()?;
        ensure!(
            !overlap(&root, &fixtures),
            "Managed storage must be separate from project fixtures"
        );
        for path in [public, sites] {
            if let Ok(served) = path.canonicalize() {
                ensure!(
                    !root.starts_with(served),
                    "Managed storage must be outside served directories"
                );
            }
        }
        let directory = File::open(&root)?;
        let store = Self { root, directory };
        store.check_access()?;
        Ok(store)
    }

    pub fn check_access(&self) -> Result<()> {
        let info = self.root.symlink_metadata()?;
        let opened = self.directory.metadata()?;
        ensure!(
            info.is_dir() && info.mode() & 0o777 == 0o700,
            "Managed storage directory must be private (0700)"
        );
        ensure!(
            info.dev() == opened.dev() && info.ino() == opened.ino(),
            "Managed storage directory changed; restart the application"
        );
        rustix::fs::accessat(
            rustix::fs::CWD,
            &self.root,
            rustix::fs::Access::READ_OK
                | rustix::fs::Access::WRITE_OK
                | rustix::fs::Access::EXEC_OK,
            rustix::fs::AtFlags::EACCESS,
        )?;
        Ok(())
    }

    pub fn name(&self, id: Uuid) -> PathBuf {
        self.root.join(id.to_string())
    }

    pub fn read(&self, id: Uuid) -> io::Result<File> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(self.name(id))?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid managed object",
            ));
        }
        Ok(file)
    }

    pub fn sync(&self) -> io::Result<()> {
        self.directory.sync_all()
    }

    pub fn remove(&self, id: Uuid) -> io::Result<()> {
        match std::fs::remove_file(self.name(id)) {
            Ok(()) => self.sync(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    // Local input snapshots are published once and never overwritten by a retry.
    pub fn snapshot(
        &self,
        id: Uuid,
        source: impl FnOnce() -> io::Result<File>,
        limit: u64,
    ) -> Result<(i64, String)> {
        let staging = self.root.join(format!(".local-{id}"));
        if let Ok(file) = self.read(id) {
            let _ = std::fs::remove_file(&staging);
            return fingerprint(file, limit);
        }
        // One staging inode per job stays charged to its reservation across
        // restarts. A disconnected worker may still hold the filesystem lock.
        let mut output = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&staging)?;
        rustix::fs::flock(
            &output,
            rustix::fs::FlockOperation::NonBlockingLockExclusive,
        )?;
        if let Ok(file) = self.read(id) {
            let _ = std::fs::remove_file(&staging);
            return fingerprint(file, limit);
        }
        output.set_len(0)?;
        let mut input = source()?.take(limit + 1);
        let result = copy_hash(&mut input, &mut output, limit)?;
        output.sync_all()?;
        // Make the immutable source visible without replacing a previously
        // published file. A crash before unlink leaves two names for one inode.
        std::fs::hard_link(&staging, self.name(id))?;
        std::fs::remove_file(&staging)?;
        self.sync()?;
        Ok(result)
    }
}

fn overlap(left: &Path, right: &Path) -> bool {
    left.starts_with(right) || right.starts_with(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn provisions_private_storage_and_detects_revoked_access() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("storage/esocial");
        let storage = Storage::open(path.clone(), None).unwrap();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(
            path.parent()
                .unwrap()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(storage.check_access().is_err());
        assert!(Storage::open(path.clone(), None).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(Storage::open(PathBuf::from("fixtures/private"), None).is_err());
        let fixtures = temp.path().join("fixtures");
        std::fs::create_dir(&fixtures).unwrap();
        let redirected = temp.path().join("redirected");
        std::os::unix::fs::symlink(&fixtures, &redirected).unwrap();
        assert!(Storage::open_with_fixtures(redirected.join("managed"), None, fixtures).is_err());
        assert!(!redirected.join("managed").exists());
    }
}

pub(super) fn fingerprint(file: File, limit: u64) -> Result<(i64, String)> {
    copy_hash(&mut file.take(limit + 1), &mut io::sink(), limit)
}

fn copy_hash(source: &mut impl Read, target: &mut impl Write, limit: u64) -> Result<(i64, String)> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        ensure!(bytes <= limit, "source_limit");
        hash.update(&buffer[..count]);
        target.write_all(&buffer[..count])?;
    }
    ensure!(bytes > 0, "empty_source");
    Ok((bytes as i64, format!("{:x}", hash.finalize())))
}

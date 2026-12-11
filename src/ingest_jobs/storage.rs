use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{DirBuilder, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) struct Storage {
    pub root: PathBuf,
    directory: File,
    shared: bool,
}

impl Storage {
    pub fn open(path: PathBuf, site_root: Option<&str>, shared: bool) -> Result<Self> {
        Self::open_with_fixtures(path, site_root, std::path::absolute("fixtures")?, shared)
    }

    fn open_with_fixtures(
        path: PathBuf,
        site_root: Option<&str>,
        fixtures: PathBuf,
        shared: bool,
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

        if !shared {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&absolute)
                .context("Cannot provision managed storage directory")?;
        }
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
        let store = Self {
            root,
            directory,
            shared,
        };
        store.check_access()?;
        Ok(store)
    }

    pub fn check_access(&self) -> Result<()> {
        let info = self.root.symlink_metadata()?;
        let opened = self.directory.metadata()?;
        ensure!(
            info.is_dir() && info.mode() & 0o7777 == if self.shared { 0o2770 } else { 0o700 },
            "Managed storage must use mode 0700 (private) or 2770 (explicit shared service group)"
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

    pub(super) fn available_bytes(&self) -> Result<u64> {
        self.check_access()?;
        let volume = rustix::fs::fstatvfs(&self.directory)?;
        Ok(volume.f_bavail.saturating_mul(volume.f_frsize))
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

    pub fn retained_permissions(&self) -> std::fs::Permissions {
        std::fs::Permissions::from_mode(if self.shared { 0o640 } else { 0o600 })
    }

    pub fn worker_scratch(&self, configured: Option<&Path>) -> Result<PathBuf> {
        let Some(path) = configured else {
            ensure!(
                !self.shared,
                "Configure a private ESOCIAL_WORKER_SCRATCH_DIR outside managed storage"
            );
            return Ok(self.root.clone());
        };
        let scratch = Storage::open(path.to_path_buf(), None, false)?;
        ensure!(
            !overlap(&scratch.root, &self.root),
            "Worker scratch and retained storage must be separate"
        );
        Ok(scratch.root)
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
        output.set_permissions(self.retained_permissions())?;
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
        let storage = Storage::open(path.clone(), None, false).unwrap();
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
        assert!(Storage::open(path.clone(), None, false).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(Storage::open(PathBuf::from("fixtures/private"), None, false).is_err());
        let fixtures = temp.path().join("fixtures");
        std::fs::create_dir(&fixtures).unwrap();
        let redirected = temp.path().join("redirected");
        std::os::unix::fs::symlink(&fixtures, &redirected).unwrap();
        assert!(
            Storage::open_with_fixtures(redirected.join("managed"), None, fixtures, false).is_err()
        );
        assert!(!redirected.join("managed").exists());
    }
    #[test]
    fn parser_uses_verified_nested_archive_after_retained_bytes_change() {
        use std::io::Cursor;
        use zip::{write::SimpleFileOptions, ZipWriter};

        fn zip(name: &str, bytes: &[u8]) -> Vec<u8> {
            let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
            writer.finish().unwrap().into_inner()
        }

        let directory = tempfile::tempdir().unwrap();
        let retained = directory.path().join("retained.zip");
        let inner = zip(
            "event.xml",
            b"<eSocial><evtRemun Id='Fictional'/></eSocial>",
        );
        let approved = zip("nested.zip", &inner);
        std::fs::write(&retained, &approved).unwrap();
        let expected = (
            approved.len() as i64,
            format!("{:x}", Sha256::digest(&approved)),
        );
        let open = || File::open(&retained).unwrap();
        let copy = || verified_snapshot(open(), approved.len() as u64, &expected, directory.path());

        let snapshot = copy().unwrap();
        // An overwrite on the original inode does not change the approved copy.
        std::fs::write(&retained, vec![0; approved.len()]).unwrap();
        assert!(copy().unwrap_err().to_string().contains("source_changed"));
        std::fs::remove_file(&retained).unwrap();
        std::fs::write(&retained, b"replacement file").unwrap();
        assert!(copy().is_err());

        let progress = module_esocial::ingestion::index_source(
            snapshot,
            approved.len() as u64,
            directory.path(),
            module_esocial::ingestion::SourceMode::Full,
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(progress.xml_documents, 1);
        assert_eq!(progress.nested_archives, 1);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}

pub(super) fn verified_snapshot(
    source: File,
    limit: u64,
    expected: &(i64, String),
    scratch: &Path,
) -> Result<File> {
    use rustix::fs::{Mode, OFlags};
    // No path names the snapshot. The worker-private directory and separate
    // service UID protect it from the processes that can edit retained files.
    let mut output = File::from(rustix::fs::open(
        scratch,
        OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    let count = io::copy(&mut source.take(limit + 1), &mut output)?;
    ensure!(
        count == expected.0 as u64 && count <= limit,
        "source_changed"
    );
    output.set_permissions(std::fs::Permissions::from_mode(0o400))?;
    let mut snapshot = File::open(format!("/proc/self/fd/{}", output.as_raw_fd()))?;
    drop(output);
    let observed = copy_hash(&mut (&mut snapshot).take(limit + 1), &mut io::sink(), limit)?;
    ensure!(&observed == expected, "source_changed");
    snapshot.seek(SeekFrom::Start(0))?;
    Ok(snapshot)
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

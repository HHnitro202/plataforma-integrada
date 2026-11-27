//! Access immediate children through an opened directory, even if paths are renamed.
use super::{ApiError, ApiResult};
use crate::esocial::LocalFile;
use module_esocial::model::ErrorCode;
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path};

const MAX_DIRECTORY_ENTRIES: usize = 10_000;

pub(crate) struct LocalDirectory(File, &'static [&'static str]);

impl LocalDirectory {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        Self::for_extensions(path, &["zip", "xml"])
    }

    pub fn for_extensions(
        path: &Path,
        extensions: &'static [&'static str],
    ) -> std::io::Result<Self> {
        let options = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Ok(Self(
            File::from(fs::open(path, options, Mode::empty())?),
            extensions,
        ))
    }

    pub fn files(&self) -> ApiResult<Vec<LocalFile>> {
        let mut files: Vec<_> = self
            .eligible()?
            .into_iter()
            .map(|(name, size_bytes)| LocalFile {
                id: file_id(&name),
                name: redact_filename(&name),
                size_bytes,
            })
            .collect();
        files.sort_unstable_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        Ok(files)
    }

    pub fn file(&self, id: &str) -> ApiResult<File> {
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ErrorCode::LocalFileUnavailable.into());
        }
        let name = self
            .eligible()?
            .into_iter()
            .find(|(name, _)| file_id(name) == id)
            .map(|(name, _)| name)
            .ok_or(ApiError(ErrorCode::LocalFileUnavailable))?;
        let options = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = fs::openat(&self.0, name.as_str(), options, Mode::empty())
            .map(File::from)
            .map_err(|_| ErrorCode::LocalFileUnavailable)?;
        if !file.metadata().is_ok_and(|info| info.is_file()) {
            return Err(ErrorCode::LocalFileUnavailable.into());
        }
        Ok(file)
    }

    fn eligible(&self) -> ApiResult<Vec<(String, Option<u64>)>> {
        let list = Dir::read_from(&self.0).map_err(|_| ErrorCode::LocalUnavailable)?;
        let mut files = Vec::new();
        for (index, entry) in list.enumerate() {
            if index == MAX_DIRECTORY_ENTRIES {
                return Err(ErrorCode::LocalUnavailable.into());
            }
            let entry = entry.map_err(|_| ErrorCode::LocalUnavailable)?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !matches!(
                Path::new(name).extension().and_then(|ext| ext.to_str()),
                Some(ext) if self.1.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))
            ) || name.chars().any(char::is_control)
            {
                continue;
            }
            if let Ok(stat) = fs::statat(&self.0, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
                    files.push((name.into(), u64::try_from(stat.st_size).ok()));
                }
            }
        }
        Ok(files)
    }
}

fn file_id(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.as_bytes()))
}

pub(crate) fn redact_filename(name: &str) -> String {
    let mut remainder = name;
    let mut label = String::with_capacity(name.len());
    while !remainder.is_empty() {
        if let Some(cpf) = remainder.as_bytes().get(..14).filter(|cpf| {
            cpf.iter().enumerate().all(|(index, byte)| match index {
                3 | 7 => *byte == b'.',
                11 => *byte == b'-',
                _ => byte.is_ascii_digit(),
            })
        }) {
            label.push_str("***.***.***-**");
            remainder = &remainder[cpf.len()..];
            continue;
        }
        let digits = remainder.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            if digits >= 11 {
                label.push_str("***");
                label.push_str(&remainder[digits - 2..digits]);
            } else {
                label.push_str(&remainder[..digits]);
            }
            remainder = &remainder[digits..];
        } else if let Some(character) = remainder.chars().next() {
            label.push(character);
            remainder = &remainder[character.len_utf8()..];
        }
    }
    label
}

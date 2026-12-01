//! Single-file multipart uploads with a bounded header and at most one
//! write-sized chunk plus delimiter look-behind in the parser.

use super::{http::Problem, Config};
use axum::{
    body::Body,
    http::{header, HeaderMap},
};
use futures_util::StreamExt;
use memchr::memmem;
use sha2::{Digest, Sha256};
use tokio::{fs::File, io::AsyncWriteExt};
use uuid::Uuid;

pub(super) const OVERHEAD: u64 = 16 * 1024;
const WRITE_SIZE: usize = 64 * 1024;

pub(super) fn boundary(headers: &HeaderMap, limit: u64) -> Result<String, Problem> {
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|size| size > limit + OVERHEAD)
    {
        return Err(Problem::limit());
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(Problem::invalid)?;
    let boundary = multer::parse_boundary(content_type).map_err(|_| Problem::invalid())?;
    if boundary.is_empty()
        || boundary.len() > 70
        || boundary
            .bytes()
            .any(|byte| !byte.is_ascii() || byte.is_ascii_control())
    {
        return Err(Problem::invalid());
    }
    Ok(boundary)
}

pub(super) async fn stream(
    body: Body,
    boundary: String,
    config: &Config,
    id: Uuid,
    limit: u64,
) -> Result<(i64, String), Problem> {
    let mut destination = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(config.store.name(id))
        .await
        .map_err(|_| Problem::storage())?;
    let source = stream_into(body, &boundary, &mut destination, limit).await?;
    destination
        .set_permissions(config.store.retained_permissions())
        .await
        .map_err(|_| Problem::storage())?;
    drop(destination);
    let store = config.store.clone();
    tokio::task::spawn_blocking(move || store.sync())
        .await
        .map_err(|_| Problem::storage())?
        .map_err(|_| Problem::storage())?;
    Ok(source)
}

pub(super) async fn stream_into(
    body: Body,
    boundary: &str,
    destination: &mut tokio::fs::File,
    limit: u64,
) -> Result<(i64, String), Problem> {
    let mut parts = body.into_data_stream();
    let mut writer = SourceWriter {
        file: &mut *destination,
        len: 0,
        hash: Sha256::new(),
        max: limit,
    };
    let mut received = 0;
    let mut tail = Vec::with_capacity(WRITE_SIZE + 96);
    let mut has_header = false;
    let mut closed = false;
    let start = format!("--{boundary}\r\n");
    let marker = format!("\r\n--{boundary}");
    let marker = marker.as_bytes();

    while let Some(chunk) = parts.next().await {
        let chunk = chunk.map_err(|_| Problem::invalid())?;
        if chunk.len() as u64 > limit + OVERHEAD - received {
            return Err(Problem::limit());
        }
        received += chunk.len() as u64;
        for chunk in chunk.chunks(WRITE_SIZE) {
            tail.extend_from_slice(chunk);
            if !has_header {
                let Some(header_end) = memmem::find(&tail, b"\r\n\r\n") else {
                    if tail.len() as u64 >= OVERHEAD {
                        return Err(Problem::invalid());
                    }
                    continue;
                };
                if (header_end + 4) as u64 > OVERHEAD {
                    return Err(Problem::invalid());
                }
                let fields = tail[..header_end]
                    .strip_prefix(start.as_bytes())
                    .ok_or_else(Problem::invalid)?;
                check_header(fields)?;
                tail.drain(..header_end + 4);
                has_header = true;
            }
            if !closed {
                let mut from = 0;
                while let Some(offset) = memmem::find(&tail[from..], marker) {
                    let offset = from + offset;
                    let end = offset + marker.len();
                    let Some(suffix) = tail.get(end..end + 2) else {
                        break;
                    };
                    match suffix {
                        b"--" => {
                            writer.write(&tail[..offset]).await?;
                            tail.drain(..end + 2);
                            closed = true;
                            break;
                        }
                        b"\r\n" => return Err(Problem::invalid()),
                        _ => from = offset + 1,
                    }
                }
                if !closed {
                    let flush = tail.len().saturating_sub(marker.len() + 1);
                    writer.write(&tail[..flush]).await?;
                    tail.drain(..flush);
                }
            }
            if closed && !b"\r\n".starts_with(&tail) {
                return Err(Problem::invalid());
            }
        }
    }
    if !closed || writer.len == 0 || !(tail.is_empty() || tail == b"\r\n") {
        return Err(Problem::invalid());
    }
    let source = (writer.len as i64, format!("{:x}", writer.hash.finalize()));
    destination
        .sync_all()
        .await
        .map_err(|_| Problem::storage())?;
    Ok(source)
}

fn check_header(fields: &[u8]) -> Result<(), Problem> {
    let fields = std::str::from_utf8(fields).map_err(|_| Problem::invalid())?;
    let mut disposition = false;
    for line in fields.split("\r\n") {
        let (header, value) = line.split_once(':').ok_or_else(Problem::invalid)?;
        if header.eq_ignore_ascii_case("content-disposition") {
            if disposition || disposition_name(value) != Some("file") {
                return Err(Problem::invalid());
            }
            disposition = true;
        }
    }
    if disposition {
        Ok(())
    } else {
        Err(Problem::invalid())
    }
}

fn disposition_name(value: &str) -> Option<&str> {
    let (kind, mut parameters) = value.trim().split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("form-data") {
        return None;
    }
    let mut name = None;
    while !parameters.trim().is_empty() {
        let (parameter, value) = parameters.split_once('=')?;
        let value = value.trim_start();
        let (value, remaining) = if let Some(quoted) = value.strip_prefix('"') {
            let mut escaped = false;
            let end = quoted.char_indices().find_map(|(index, character)| {
                if escaped {
                    escaped = false;
                    None
                } else if character == '\\' {
                    escaped = true;
                    None
                } else {
                    (character == '"').then_some(index)
                }
            })?;
            (&quoted[..end], &quoted[end + 1..])
        } else {
            let end = value.find(';').unwrap_or(value.len());
            (value[..end].trim(), &value[end..])
        };
        if parameter.trim().eq_ignore_ascii_case("name") && name.replace(value).is_some() {
            return None;
        }
        let rest = remaining.trim_start();
        parameters = if rest.is_empty() {
            ""
        } else {
            rest.strip_prefix(';')?
        };
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_file_disposition_independent_of_filename() {
        assert_eq!(
            disposition_name(r#"form-data; filename="example;month.zip"; name="file""#),
            Some("file")
        );
        assert_eq!(
            disposition_name("form-data; name=file; filename=test.xml"),
            Some("file")
        );
        assert_eq!(
            disposition_name("form-data; name=file; name=unexpected"),
            None
        );
        assert_eq!(
            disposition_name(r#"form-data; filename="contains;name=file""#),
            None
        );
    }
}

struct SourceWriter<'a> {
    file: &'a mut File,
    len: u64,
    hash: Sha256,
    max: u64,
}

impl SourceWriter<'_> {
    async fn write(&mut self, data: &[u8]) -> Result<(), Problem> {
        if (data.len() as u64) > self.max - self.len {
            return Err(Problem::limit());
        }
        self.hash.update(data);
        self.file
            .write_all(data)
            .await
            .map_err(|_| Problem::storage())?;
        self.len += data.len() as u64;
        Ok(())
    }
}

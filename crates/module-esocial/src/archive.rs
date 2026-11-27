use crate::{model::ErrorCode, payroll::failure};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

struct ArchiveLimits {
    archive: u64,
    xml: u64,
    expanded: u64,
    entries: u64,
    depth: u8,
}

pub const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;

const LIMITS: ArchiveLimits = ArchiveLimits {
    archive: MAX_ARCHIVE_BYTES,
    xml: 16 * 1024 * 1024,
    expanded: 512 * 1024 * 1024,
    entries: 50_000,
    depth: 4,
};

#[derive(Debug, Default, Serialize)]
pub struct Inventory {
    pub nested_archives: u64,
    pub xml_files: u64,
    pub valid_xml: u64,
    pub invalid_xml: u64,
    pub unknown_xml: u64,
    pub remuneration_retifications: u64,
    pub xml_with_receipt: u64,
    pub event_types: BTreeMap<String, u64>,
    pub entries_scanned: u64,
    pub expanded_bytes: u64,
}

pub fn inspect(path: &Path) -> Result<Inventory> {
    let file = File::open(path).context("cannot open archive")?;
    visit_archive(file, &LIMITS, |xml, inv| {
        classify(xml, inv);
        Ok(())
    })
}

fn visit_archive<R: Read + Seek>(
    source: R,
    limits: &ArchiveLimits,
    visit_xml: impl FnMut(&[u8], &mut Inventory) -> Result<()>,
) -> Result<Inventory> {
    visit_archive_with_spill(source, limits, None, visit_xml)
}

fn visit_archive_with_spill<R: Read + Seek>(
    mut source: R,
    limits: &ArchiveLimits,
    spill: Option<&Path>,
    mut visit_xml: impl FnMut(&[u8], &mut Inventory) -> Result<()>,
) -> Result<Inventory> {
    if source.seek(SeekFrom::End(0))? > limits.archive {
        bail!(failure(
            ErrorCode::ArchiveLimit,
            "archive exceeds size limit"
        ));
    }
    source.rewind()?;
    let mut inv = Inventory::default();
    scan(source, 0, limits, spill, &mut inv, &mut visit_xml)?;
    Ok(inv)
}

fn scan<R: Read + Seek>(
    mut source: R,
    depth: u8,
    limits: &ArchiveLimits,
    spill: Option<&Path>,
    inv: &mut Inventory,
    visit_xml: &mut impl FnMut(&[u8], &mut Inventory) -> Result<()>,
) -> Result<()> {
    if depth > limits.depth {
        bail!(failure(
            ErrorCode::ArchiveLimit,
            "nested archive depth limit exceeded"
        ));
    }
    if spill.is_some() {
        validate_central_directory(&mut source, limits.entries)?;
        source.rewind()?;
    }
    let mut zip = ZipArchive::new(source).context(failure(
        ErrorCode::InvalidArchive,
        "invalid or unsupported ZIP",
    ))?;
    for i in 0..zip.len() {
        inv.entries_scanned += 1;
        if inv.entries_scanned > limits.entries {
            bail!(failure(
                ErrorCode::ArchiveLimit,
                "archive entry count limit exceeded"
            ));
        }
        let mut entry = zip
            .by_index(i)
            .context(failure(ErrorCode::InvalidArchive, "cannot read ZIP entry"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_ascii_lowercase();
        let is_zip = name.ends_with(".zip");
        let is_xml = name.ends_with(".xml");
        if !is_zip && !is_xml {
            continue;
        }
        let cap = if is_zip {
            if spill.is_some() {
                MAX_ARCHIVE_BYTES
            } else {
                limits.archive
            }
        } else {
            limits.xml
        };
        let remaining = limits.expanded.saturating_sub(inv.expanded_bytes);
        let cap = cap.min(remaining);
        if entry.size() > cap {
            bail!(failure(
                ErrorCode::ArchiveLimit,
                "archive expansion limit exceeded"
            ));
        }
        if let Some(directory) = spill.filter(|_| is_zip) {
            // The temporary file has no directory entry and disappears on close or process exit.
            let mut nested =
                tempfile::tempfile_in(directory).context("cannot create ZIP scratch file")?;
            let count = std::io::copy(&mut (&mut entry).take(cap + 1), &mut nested)
                .context("cannot spool nested ZIP")?;
            if count > cap {
                bail!(failure(
                    ErrorCode::ArchiveLimit,
                    "archive expansion limit exceeded"
                ));
            }
            inv.expanded_bytes += count;
            inv.nested_archives += 1;
            nested.rewind()?;
            scan(nested, depth + 1, limits, spill, inv, visit_xml)?;
            continue;
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(cap + 1)
            .read_to_end(&mut bytes)
            .context(failure(
                ErrorCode::InvalidArchive,
                "cannot decompress entry",
            ))?;
        if bytes.len() as u64 > cap {
            bail!(failure(
                ErrorCode::ArchiveLimit,
                "archive expansion limit exceeded"
            ));
        }
        inv.expanded_bytes += bytes.len() as u64;
        if is_zip {
            inv.nested_archives += 1;
            scan(Cursor::new(bytes), depth + 1, limits, spill, inv, visit_xml)?;
        } else {
            inv.xml_files += 1;
            visit_xml(&bytes, inv)?;
        }
    }
    Ok(())
}

// Bound ZIP directory allocations before constructing ZipArchive. The supported
// entry and input sizes are below ZIP64 thresholds.
fn validate_central_directory(source: &mut (impl Read + Seek), entries: u64) -> Result<()> {
    let size = source.seek(SeekFrom::End(0))?;
    let mut tail = vec![0; size.min(22 + u16::MAX as u64) as usize];
    source.seek(SeekFrom::End(-(tail.len() as i64)))?;
    source.read_exact(&mut tail)?;
    let (offset, directory) = tail
        .windows(22)
        .enumerate()
        .rev()
        .find(|(offset, footer)| {
            footer.starts_with(b"PK\x05\x06")
                && offset + 22 + usize::from(u16::from_le_bytes([footer[20], footer[21]]))
                    == tail.len()
        })
        .context(failure(ErrorCode::InvalidArchive, "missing ZIP directory"))?;
    if directory[4..8] != [0, 0, 0, 0]
        || directory[8..10] != directory[10..12]
        || (offset >= 20 && &tail[offset - 20..offset - 16] == b"PK\x06\x07")
    {
        bail!(failure(
            ErrorCode::InvalidArchive,
            "split or ZIP64 archives are unsupported"
        ));
    }
    let count = u16::from_le_bytes([directory[10], directory[11]]);
    let bytes = u32::from_le_bytes(directory[12..16].try_into().unwrap());
    if u64::from(count) > entries || bytes > 16 * 1024 * 1024 {
        bail!(failure(
            ErrorCode::ArchiveLimit,
            "ZIP directory exceeds limits"
        ));
    }
    let start = u32::from_le_bytes(directory[16..20].try_into().unwrap());
    let footer_start = size - tail.len() as u64 + offset as u64;
    if u64::from(start) + u64::from(bytes) != footer_start {
        bail!(failure(
            ErrorCode::InvalidArchive,
            "invalid ZIP directory offsets"
        ));
    }
    Ok(())
}

pub(super) fn visit_persistent<R: Read + Seek>(
    mut source: R,
    raw_limit: u64,
    scratch: &Path,
    mut visit_xml: impl FnMut(&[u8], &mut Inventory) -> Result<()>,
) -> Result<Inventory> {
    let mut prefix = [0; 2];
    let zip = source.read_exact(&mut prefix).is_ok() && prefix == *b"PK";
    source.rewind()?;
    if zip {
        let limits = ArchiveLimits {
            archive: raw_limit,
            ..LIMITS
        };
        return visit_archive_with_spill(source, &limits, Some(scratch), visit_xml);
    }
    let mut inventory = Inventory::default();
    visit_input(source, |bytes, _| {
        inventory.entries_scanned = 1;
        inventory.xml_files = 1;
        inventory.expanded_bytes = bytes.len() as u64;
        visit_xml(bytes, &mut inventory)
    })?;
    Ok(inventory)
}

pub(super) fn visit_input<R: Read + Seek>(
    mut source: R,
    mut visit_xml: impl FnMut(&[u8], bool) -> Result<()>,
) -> Result<()> {
    let size = source.seek(SeekFrom::End(0))?;
    if size > LIMITS.archive {
        bail!(failure(
            ErrorCode::ArchiveLimit,
            "archive exceeds size limit"
        ));
    }
    source.rewind()?;

    let mut source = BufReader::new(source);
    let mut prefix = Vec::new();
    source.by_ref().take(3).read_to_end(&mut prefix)?;
    source.rewind()?;
    if prefix.starts_with(b"PK") {
        visit_archive(source, &LIMITS, |bytes, _| visit_xml(bytes, false))?;
        return Ok(());
    }
    if prefix == b"\xef\xbb\xbf" {
        source.seek(SeekFrom::Start(3))?;
    }
    // Match XML after its UTF-8 BOM and/or leading XML whitespace.
    let mut whitespace = 0;
    loop {
        let chunk = source.fill_buf()?;
        let first = chunk.iter().position(|byte| !byte.is_ascii_whitespace());
        match first {
            Some(index) if chunk[index] == b'<' => break,
            Some(_) => bail!(failure(
                ErrorCode::UnsupportedFormat,
                "expected ZIP or eSocial XML"
            )),
            None if chunk.is_empty() => {
                bail!(failure(
                    ErrorCode::UnsupportedFormat,
                    "expected ZIP or eSocial XML"
                ));
            }
            None => {
                let length = chunk.len();
                whitespace += length as u64;
                if whitespace > LIMITS.xml {
                    bail!(failure(ErrorCode::ArchiveLimit, "XML exceeds size limit"));
                }
                source.consume(length);
            }
        }
    }
    if size > LIMITS.xml {
        bail!(failure(ErrorCode::ArchiveLimit, "XML exceeds size limit"));
    }
    source.rewind()?;
    let mut bytes = Vec::new();
    source.take(LIMITS.xml + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMITS.xml {
        bail!(failure(ErrorCode::ArchiveLimit, "XML exceeds size limit"));
    }
    visit_xml(&bytes, true)
}

fn classify(bytes: &[u8], inv: &mut Inventory) {
    let Ok(doc) = xml_document(bytes) else {
        inv.invalid_xml += 1;
        return;
    };
    inv.valid_xml += 1;
    let root = doc.root_element();
    if root.tag_name().name() != "eSocial" {
        inv.unknown_xml += 1;
        return;
    }
    // Prefer the original event in download wrappers, never the signed receipt.
    let event_root = root
        .children()
        .find(|n| n.has_tag_name("retornoProcessamentoDownload"))
        .and_then(|n| n.children().find(|n| n.has_tag_name("evento")))
        .and_then(|n| n.children().find(|n| n.has_tag_name("eSocial")))
        .unwrap_or(root);
    let event = event_root.children().find(|n| {
        n.is_element() && n.tag_name().name().starts_with("evt") && n.attribute("Id").is_some()
    });
    let Some(event) = event else {
        inv.unknown_xml += 1;
        return;
    };
    let kind = event.tag_name().name();
    *inv.event_types.entry(kind.to_owned()).or_default() += 1;
    if kind == "evtRemun"
        && event
            .children()
            .find(|n| n.has_tag_name("ideEvento"))
            .and_then(|n| n.children().find(|n| n.has_tag_name("indRetif")))
            .and_then(|n| n.text())
            .map(str::trim)
            == Some("2")
    {
        inv.remuneration_retifications += 1;
    }
    if root.descendants().any(|n| {
        n.has_tag_name("retornoEvento")
            && n.descendants().any(|r| {
                r.has_tag_name("nrRecibo") && r.text().is_some_and(|v| !v.trim().is_empty())
            })
    }) {
        inv.xml_with_receipt += 1;
    }
}

pub(super) fn xml_document(bytes: &[u8]) -> Result<roxmltree::Document<'_>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| failure(ErrorCode::InvalidXml, "XML entry is not UTF-8"))?;
    // The default parser rejects DTDs. Avoid exposing XML in diagnostics.
    roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|_| failure(ErrorCode::InvalidXml, "malformed or unsupported XML entry").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[test]
    fn nested_archive_and_retification() {
        let xml = br#"<eSocial xmlns="urn:test"><retornoProcessamentoDownload><evento><eSocial><evtRemun Id="ID1"><ideEvento><indRetif>2</indRetif></ideEvento></evtRemun></eSocial></evento><recibo><eSocial><retornoEvento><recibo><nrRecibo>test</nrRecibo></recibo></retornoEvento></eSocial></recibo></retornoProcessamentoDownload></eSocial>"#;
        let mut inner = ZipWriter::new(Cursor::new(Vec::new()));
        inner
            .start_file("event.xml", SimpleFileOptions::default())
            .unwrap();
        inner.write_all(xml).unwrap();
        inner
            .start_file("bad.xml", SimpleFileOptions::default())
            .unwrap();
        inner.write_all(b"<bad").unwrap();
        let inner = inner.finish().unwrap().into_inner();
        let mut outer = ZipWriter::new(Cursor::new(Vec::new()));
        outer
            .start_file("inner.zip", SimpleFileOptions::default())
            .unwrap();
        outer.write_all(&inner).unwrap();
        let mut inv = Inventory::default();
        scan(
            Cursor::new(outer.finish().unwrap().into_inner()),
            0,
            &LIMITS,
            None,
            &mut inv,
            &mut |xml, inv| {
                classify(xml, inv);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(inv.nested_archives, 1);
        assert_eq!(inv.xml_files, 2);
        assert_eq!(inv.invalid_xml, 1);
        assert_eq!(inv.event_types.get("evtRemun"), Some(&1));
        assert_eq!(inv.remuneration_retifications, 1);
        assert_eq!(inv.xml_with_receipt, 1);
    }

    fn zip_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in entries {
            archive
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(content).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn rejects_oversized_archives_and_entries() {
        let zip = zip_entries(&[("event.xml", b"<xml/>")]);
        let root_limit = ArchiveLimits {
            archive: zip.len() as u64 - 1,
            ..LIMITS
        };
        let error = visit_archive(Cursor::new(&zip), &root_limit, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.to_string(), "archive exceeds size limit");

        let xml_limit = ArchiveLimits { xml: 5, ..LIMITS };
        let error = visit_archive(Cursor::new(&zip), &xml_limit, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.to_string(), "archive expansion limit exceeded");
    }

    #[test]
    fn shares_entry_and_expansion_budgets_across_nested_archives() {
        let inner = zip_entries(&[("two.xml", b"<b/>")]);
        let outer = zip_entries(&[("one.xml", b"<a/>"), ("inner.zip", &inner)]);
        let limits = ArchiveLimits {
            entries: 3,
            expanded: inner.len() as u64 + 8,
            ..LIMITS
        };
        let inventory = visit_archive(Cursor::new(&outer), &limits, |_, _| Ok(())).unwrap();
        assert_eq!(inventory.entries_scanned, 3);
        assert_eq!(inventory.expanded_bytes, limits.expanded);

        let entry_limit = ArchiveLimits {
            entries: 2,
            ..limits
        };
        let error = visit_archive(Cursor::new(&outer), &entry_limit, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.to_string(), "archive entry count limit exceeded");
        let expansion_limit = ArchiveLimits {
            expanded: limits.expanded - 1,
            ..limits
        };
        let error =
            visit_archive(Cursor::new(&outer), &expansion_limit, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.to_string(), "archive expansion limit exceeded");
    }

    #[test]
    fn rejects_excess_nesting() {
        let mut archive = zip_entries(&[("event.xml", b"<xml/>")]);
        for _ in 0..=LIMITS.depth {
            archive = zip_entries(&[("nested.zip", &archive)]);
        }
        let error = visit_archive(Cursor::new(&archive), &LIMITS, |_, _| Ok(())).unwrap_err();
        assert_eq!(error.to_string(), "nested archive depth limit exceeded");
    }
}

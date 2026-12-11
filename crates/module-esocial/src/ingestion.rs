//! Bounded source indexing. Parsing is independent of PostgreSQL and transport.

use crate::{
    archive::visit_persistent,
    business::{self, BusinessDocument},
    model::ErrorCode,
};
use anyhow::{bail, Context, Result};
use platform_core::identifier::normalize_esocial_employer;
use roxmltree::{Document, Node, ParsingOptions};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
    path::Path,
};

pub const SCRATCH_BYTES_PER_WORKER: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Progress {
    pub entries: i64,
    pub xml_documents: i64,
    pub nested_archives: i64,
    pub remuneration_events: i64,
    pub expanded_bytes: i64,
}

#[derive(Debug, Serialize)]
pub struct SourceDocument {
    pub ordinal: i64,
    pub xml_hash: String,
    pub xml_bytes: i32,
    pub metadata: Option<EventMetadata>,
    pub business: Option<BusinessDocument>,
    pub cadastral: Option<crate::cadastral::Evidence>,
}

#[derive(Debug, Serialize)]
pub struct EventMetadata {
    pub event_type: String,
    pub event_id: String,
    pub layout: Option<String>,
    pub environment: Option<String>,
    pub employer_type: Option<String>,
    pub employer_number: Option<String>,
    pub competence: Option<String>,
    pub assessment: Option<String>,
    pub retification: Option<String>,
    pub referenced_receipt: Option<String>,
    pub actual_receipt: Option<String>,
    pub response: Option<String>,
    pub worker_cpf: Option<String>,
    pub applicable_dates: BTreeMap<String, BTreeSet<String>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub rubric_evidence: BTreeSet<RubricEvidence>,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct RubricEvidence {
    code: String,
    table: String,
    nature: Option<String>,
    kind: Option<String>,
    first: Option<String>,
    last: Option<String>,
    description: Option<String>,
    source: &'static str,
}

pub fn index<R: Read + Seek>(
    source: R,
    raw_limit: u64,
    scratch: &Path,
    record: impl FnMut(SourceDocument, Progress) -> Result<()>,
) -> Result<Progress> {
    index_source(source, raw_limit, scratch, SourceMode::Full, record)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceMode {
    Full,
    Cadastral,
    Absences,
}

pub fn index_source<R: Read + Seek>(
    source: R,
    raw_limit: u64,
    scratch: &Path,
    mode: SourceMode,
    mut record: impl FnMut(SourceDocument, Progress) -> Result<()>,
) -> Result<Progress> {
    let cadastral_only = mode != SourceMode::Full;
    let mut remuneration = 0;
    let mut recognized = 0;
    let inventory = visit_persistent(source, raw_limit, scratch, |bytes, inventory| {
        let text = std::str::from_utf8(bytes).context(crate::payroll::failure(
            ErrorCode::InvalidXml,
            "invalid XML encoding",
        ))?;
        let xml = Document::parse_with_options(
            text.trim_start_matches('\u{feff}'),
            ParsingOptions {
                nodes_limit: 220_000,
                ..Default::default()
            },
        )
        .map_err(|_| {
            crate::payroll::failure(
                ErrorCode::InvalidXml,
                "malformed XML or XML node limit exceeded",
            )
        })?;
        let metadata = metadata(xml.root_element());
        if let Some(event) = &metadata {
            recognized += 1;
            if !cadastral_only && event.event_type == "evtRemun" {
                remuneration += 1;
            }
        }
        let xml_hash = format!("{:x}", Sha256::digest(bytes));
        let cadastral = metadata
            .as_ref()
            .and_then(|metadata| crate::cadastral::parse(xml.root_element(), metadata, &xml_hash));
        if mode == SourceMode::Absences
            && cadastral
                .as_ref()
                .is_none_or(|event| event.event != crate::cadastral::EventType::Absence)
            || mode == SourceMode::Cadastral
                && cadastral
                    .as_ref()
                    .is_none_or(|event| event.event == crate::cadastral::EventType::Absence)
        {
            return Ok(());
        }
        let business = if cadastral_only {
            None
        } else {
            metadata
                .as_ref()
                .and_then(|metadata| business::parse(xml.root_element(), metadata, &xml_hash))
        };
        record(
            SourceDocument {
                ordinal: inventory.xml_files as i64,
                xml_hash,
                xml_bytes: bytes.len() as i32,
                // The ordinary source index only exposes fully published imports.
                metadata: metadata.filter(|_| !cadastral_only),
                business,
                cadastral,
            },
            progress(inventory, remuneration),
        )
    })?;
    if recognized == 0 {
        bail!(crate::payroll::failure(
            ErrorCode::InvalidXml,
            "source does not contain eSocial events"
        ));
    }
    Ok(progress(&inventory, remuneration))
}

fn progress(inv: &crate::Inventory, remuneration_events: i64) -> Progress {
    Progress {
        entries: inv.entries_scanned as i64,
        xml_documents: inv.xml_files as i64,
        nested_archives: inv.nested_archives as i64,
        remuneration_events,
        expanded_bytes: inv.expanded_bytes as i64,
    }
}

pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|child| child.has_tag_name(name))
}

pub(crate) fn path<'a, 'i>(node: Node<'a, 'i>, names: &[&str]) -> Option<Node<'a, 'i>> {
    names.iter().try_fold(node, |node, name| child(node, name))
}

pub(crate) fn field(node: Option<Node<'_, '_>>, name: &str) -> Option<String> {
    let text = child(node?, name)?.text()?.trim();
    (!text.is_empty() && text.len() <= 128).then(|| text.to_owned())
}

pub(crate) fn identifier_text<'a>(parent: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let mut elements = parent.children().filter(|node| node.has_tag_name(name));
    let node = elements.next()?;
    if elements.next().is_some()
        || node.children().filter(|child| child.is_text()).count() != 1
        || node.children().any(|child| child.is_element())
    {
        return None;
    }
    node.text()
}

pub(crate) fn employer_number(node: Node<'_, '_>) -> Option<String> {
    normalize_esocial_employer(
        identifier_text(node, "tpInsc")?.trim(),
        identifier_text(node, "nrInsc")?,
    )
}

fn metadata(root: Node<'_, '_>) -> Option<EventMetadata> {
    if !root.has_tag_name("eSocial") {
        return None;
    }
    let wrapper = child(root, "retornoProcessamentoDownload");
    let event_root = wrapper
        .and_then(|wrapper| path(wrapper, &["evento", "eSocial"]))
        .unwrap_or(root);
    let event = event_root.children().find(|node| {
        node.is_element()
            && node.tag_name().name().starts_with("evt")
            && node.attribute("Id").is_some()
    })?;
    let event_id = event.attribute("Id")?;
    if event_id.is_empty() || event_id.len() > 128 || event.tag_name().name().len() > 64 {
        return None;
    }
    let ide = child(event, "ideEvento");
    let employer = child(event, "ideEmpregador");
    let receipt =
        wrapper.and_then(|wrapper| path(wrapper, &["recibo", "eSocial", "retornoEvento"]));
    Some(EventMetadata {
        event_type: event.tag_name().name().into(),
        event_id: event_id.into(),
        layout: event
            .tag_name()
            .namespace()
            .filter(|text| text.len() <= 256)
            .map(str::to_owned),
        environment: field(ide, "tpAmb"),
        employer_type: field(employer, "tpInsc"),
        employer_number: employer.and_then(employer_number),
        competence: field(ide, "perApur"),
        assessment: field(ide, "indApuracao"),
        retification: field(ide, "indRetif"),
        referenced_receipt: field(ide, "nrRecibo")
            .or_else(|| field(child(event, "infoExclusao"), "nrRecEvt")),
        actual_receipt: field(
            receipt.and_then(|receipt| child(receipt, "recibo")),
            "nrRecibo",
        ),
        response: field(
            receipt.and_then(|receipt| child(receipt, "processamento")),
            "cdResposta",
        ),
        worker_cpf: [
            &["ideTrabalhador", "cpfTrab"][..],
            &["trabalhador", "cpfTrab"],
            &["ideVinculo", "cpfTrab"],
            &["ideBenef", "cpfBenef"],
            &["infoExclusao", "ideTrabalhador", "cpfTrab"],
        ]
        .into_iter()
        .find_map(|names| {
            platform_core::identifier::IdentifierKind::Cpf.normalize(path(event, names)?.text()?)
        }),
        applicable_dates: applicable_dates(event),
        rubric_evidence: rubric_evidence(event, receipt),
    })
}

fn rubric_evidence(event: Node<'_, '_>, receipt: Option<Node<'_, '_>>) -> BTreeSet<RubricEvidence> {
    let mut evidence = BTreeSet::new();
    if event.has_tag_name("evtTabRubrica") {
        if let Some(info) = child(event, "infoRubrica") {
            for version in info.children().filter(|node| node.is_element()) {
                let source = match version.tag_name().name() {
                    "inclusao" => "S-1010 inclusão",
                    "alteracao" => "S-1010 alteração",
                    "exclusao" => "S-1010 exclusão",
                    _ => continue,
                };
                let identity = child(version, "ideRubrica");
                let data = child(version, "dadosRubrica");
                if let (Some(code), Some(table)) =
                    (field(identity, "codRubr"), field(identity, "ideTabRubr"))
                {
                    let definition = RubricEvidence {
                        code: code.clone(),
                        table: table.clone(),
                        nature: field(data, "natRubr"),
                        kind: field(data, "tpRubr"),
                        description: field(data, "dscRubr"),
                        first: field(identity, "iniValid"),
                        last: field(identity, "fimValid"),
                        source,
                    };
                    if let Some(revision) = child(version, "novaValidade") {
                        evidence.insert(RubricEvidence {
                            code,
                            table,
                            nature: definition.nature.clone(),
                            kind: definition.kind.clone(),
                            description: definition.description.clone(),
                            first: field(Some(revision), "iniValid"),
                            last: field(Some(revision), "fimValid"),
                            source: "S-1010 nova validade",
                        });
                    }
                    evidence.insert(definition);
                }
            }
        }
    }
    if event.has_tag_name("evtRemun") {
        if let Some(receipt) = receipt.and_then(|node| child(node, "recibo")) {
            for group in receipt
                .children()
                .filter(|node| node.has_tag_name("rubricas"))
            {
                for rubric in group.children().filter(|node| node.has_tag_name("rubrica")) {
                    let attr = |name| {
                        rubric
                            .attribute(name)
                            .filter(|value| !value.is_empty() && value.len() <= 128)
                            .map(str::to_owned)
                    };
                    if let (Some(code), Some(table)) = (attr("cdR"), attr("idT")) {
                        evidence.insert(RubricEvidence {
                            code,
                            table,
                            nature: attr("ntR"),
                            kind: attr("tpR"),
                            first: attr("prA"),
                            last: None,
                            description: None,
                            source: "Recibo S-1200",
                        });
                    }
                }
            }
        }
    }
    evidence
}

// Supplemental layout fields are kept with their own tag names. They do not
// assign a payroll competence to events with no monthly assessment.
fn applicable_dates(event: Node<'_, '_>) -> BTreeMap<String, BTreeSet<String>> {
    let mut dates = BTreeMap::<String, BTreeSet<String>>::new();
    for node in event.descendants().filter(|node| node.is_element()) {
        let tag = node.tag_name().name();
        if !matches!(
            tag,
            "perApur"
                | "perRef"
                | "iniValid"
                | "fimValid"
                | "dtAdm"
                | "dtDeslig"
                | "dtAltera"
                | "dtIniAfast"
                | "dtTermAfast"
                | "dtInicio"
                | "dtTerm"
                | "dtPgto"
                | "dtEfetRetorno"
                | "dtEfeito"
        ) {
            continue;
        }
        if let Some(value) = node.text().map(str::trim).filter(|value| {
            matches!(value.len(), 4 | 7 | 10)
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'-')
        }) {
            dates.entry(tag.into()).or_default().insert(value.into());
        }
    }
    dates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_s1010_revisions_and_receipt_rubric_attributes() {
        let definition = Document::parse(r#"<eSocial><evtTabRubrica Id="TEST-TABLE"><infoRubrica><alteracao>
           <ideRubrica><codRubr>0007</codRubr><ideTabRubr>FOLHA</ideTabRubr><iniValid>2025-12</iniValid></ideRubrica>
           <dadosRubrica><dscRubr>Rubrica fictícia</dscRubr><natRubr>1003</natRubr><tpRubr>1</tpRubr></dadosRubrica>
           <novaValidade><iniValid>2026-01</iniValid><fimValid>2026-09</fimValid></novaValidade>
           </alteracao></infoRubrica></evtTabRubrica></eSocial>"#).unwrap();
        let facts = metadata(definition.root_element()).unwrap().rubric_evidence;
        assert_eq!(facts.len(), 2);
        assert!(facts.iter().any(|fact| fact.code == "0007"
            && fact.table == "FOLHA"
            && fact.kind.as_deref() == Some("1")
            && fact.first.as_deref() == Some("2026-01")
            && fact.last.as_deref() == Some("2026-09")));

        let wrapped = Document::parse(
            r#"<eSocial><retornoProcessamentoDownload>
           <evento><eSocial><evtRemun Id="TEST-REMUN"/></eSocial></evento>
           <recibo><eSocial><retornoEvento><recibo><rubricas>
             <rubrica cdR="0007" idT="FOLHA" ntR="1205" tpR="2" prA="2025-12"/>
             <rubrica cdR="0007" idT="FOLHA" ntR="1205" tpR="2" prA="2025-12"/>
           </rubricas></recibo></retornoEvento></eSocial></recibo>
           </retornoProcessamentoDownload></eSocial>"#,
        )
        .unwrap();
        let facts = metadata(wrapped.root_element()).unwrap().rubric_evidence;
        let fact = facts.first().unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(fact.nature.as_deref(), Some("1205"));
        assert_eq!(fact.kind.as_deref(), Some("2"));
        assert_eq!(fact.first.as_deref(), Some("2025-12"));
    }
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    use crate::synthetic_remuneration::{remuneration_zip, REMUNERATION};

    const XML: &[u8] = REMUNERATION.as_bytes();

    fn archive(name: &str, contents: &[u8]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn nested_index_matches_standalone_document_and_preserves_scope() {
        let directory = tempfile::tempdir().unwrap();
        let nested = archive("nested.ZIP", &remuneration_zip());
        let mut hashes = Vec::new();
        for (source, inner) in [(XML, 0), (nested.as_slice(), 1)] {
            let progress = index(
                Cursor::new(source),
                source.len() as u64,
                directory.path(),
                |entry, _| {
                    assert_eq!(entry.ordinal, 1);
                    let metadata = entry.metadata.unwrap();
                    assert_eq!(metadata.event_type, "evtRemun");
                    assert_eq!(metadata.competence.as_deref(), Some("2026-01"));
                    assert_eq!(metadata.response.as_deref(), Some("201"));
                    hashes.push(entry.xml_hash);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(progress.nested_archives, inner);
            assert_eq!(progress.xml_documents, 1);
            assert_eq!(progress.remuneration_events, 1);
        }
        assert_eq!(hashes[0], hashes[1]);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn persistent_parser_bounds_directory_allocation_and_rejects_invalid_xml() {
        let directory = tempfile::tempdir().unwrap();
        let mut malicious = archive("sample.xml", XML);
        let footer = malicious.len() - 22;
        malicious[footer + 8..footer + 10].copy_from_slice(&50_001u16.to_le_bytes());
        malicious[footer + 10..footer + 12].copy_from_slice(&50_001u16.to_le_bytes());
        let error = index(
            Cursor::new(&malicious),
            malicious.len() as u64,
            directory.path(),
            |_, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<crate::payroll::ProcessingError>()
                .unwrap()
                .code,
            ErrorCode::ArchiveLimit
        );
        let invalid = archive("invalid.xml", b"<eSocial>");
        let error = index(
            Cursor::new(&invalid),
            invalid.len() as u64,
            directory.path(),
            |_, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<crate::payroll::ProcessingError>()
                .unwrap()
                .code,
            ErrorCode::InvalidXml
        );
    }
}

//! Source-independent S-1200 normalization and receipt reconciliation.
mod reconciliation;
pub use reconciliation::{reconcile, Decision};

use crate::{
    ingestion::{child, employer_number, field, identifier_text, path, EventMetadata},
    model::Decimal,
    payroll::event::decimal,
};
use anyhow::{ensure, Context, Result};
use platform_core::identifier::{normalize_esocial_employer, IdentifierKind};
use roxmltree::Node;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Authority {
    pub kind: String,
    pub number: String,
    pub environment: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Remuneration,
    Exclusion,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Header {
    pub xml_hash: String,
    pub semantic_hash: String,
    pub kind: Kind,
    pub authority: Option<Authority>,
    pub event_id: String,
    pub receipt: Option<String>,
    pub reference: Option<String>,
    pub response: Option<String>,
    pub retification: Option<String>,
    pub cpf: Option<String>,
    pub competence: Option<String>,
    pub assessment: Option<String>,
    pub guide: Option<String>,
    pub issue: Option<String>,
}

impl Header {
    pub fn scope(&self) -> Option<(&str, &str, &str, Option<&str>)> {
        if self.kind != Kind::Remuneration {
            return None;
        }
        Some((
            self.cpf.as_deref()?,
            self.competence.as_deref()?,
            self.assessment.as_deref()?,
            self.guide.as_deref(),
        ))
    }

    fn accepted(&self) -> bool {
        matches!(self.response.as_deref(), Some("201" | "202")) && self.receipt.is_some()
    }

    fn dependencies(&self) -> Vec<String> {
        let Some(authority) = &self.authority else {
            return Vec::new();
        };
        // Tuple encoding keeps different registration and receipt namespaces disjoint.
        let key = |kind: &str, value| format!("{:?}/{kind}/{value}", authority);
        let mut keys = BTreeSet::from([key("event", self.event_id.clone())]);
        for receipt in [&self.receipt, &self.reference].into_iter().flatten() {
            keys.insert(key("receipt", receipt.clone()));
        }
        if let Some((cpf, period, assessment, guide)) = self.scope() {
            keys.insert(key(
                "scope",
                format!("{cpf}/{period}/{assessment}/{guide:?}"),
            ));
        }
        keys.into_iter().collect()
    }
}

#[derive(Debug, Serialize)]
pub struct BusinessDocument {
    pub header: Header,
    pub dependencies: Vec<String>,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    pub period_kind: &'static str,
    pub period: String,
    pub matricula: Option<String>,
    pub declaration_group: usize,
    pub category: Option<String>,
    pub demonstrative: Option<String>,
    pub establishment_kind: Option<String>,
    pub establishment_number: Option<String>,
    pub lotation: Option<String>,
    pub code: String,
    pub rubric_table: String,
    pub quantity: Option<Decimal>,
    pub amount: Decimal,
    pub factor: Option<Decimal>,
    pub natures: BTreeSet<String>,
}

pub(crate) fn parse(
    root: Node<'_, '_>,
    meta: &EventMetadata,
    hash: &str,
) -> Option<BusinessDocument> {
    let wrapper = child(root, "retornoProcessamentoDownload");
    let envelope = wrapper
        .and_then(|node| path(node, &["evento", "eSocial"]))
        .unwrap_or(root);
    let node = child(envelope, &meta.event_type)?;
    let exclusion = child(node, "infoExclusao");
    let kind = match meta.event_type.as_str() {
        "evtRemun" => Kind::Remuneration,
        "evtExclusao"
            if matches!(
                field(exclusion, "tpEvento").as_deref(),
                Some("S-1200" | "1200")
            ) =>
        {
            Kind::Exclusion
        }
        _ => return None,
    };
    let authority = meta
        .employer_type
        .clone()
        .zip(meta.employer_number.clone())
        .zip(meta.environment.clone())
        .map(|((kind, number), environment)| Authority {
            kind,
            number,
            environment,
        });
    let ide = child(node, "ideEvento");
    let scope = if kind == Kind::Remuneration {
        ide
    } else {
        exclusion.and_then(|node| child(node, "ideFolhaPagto"))
    };
    let cpf = if kind == Kind::Remuneration {
        child(node, "ideTrabalhador")
    } else {
        exclusion.and_then(|node| child(node, "ideTrabalhador"))
    };
    let receipt = wrapper.and_then(|node| path(node, &["recibo", "eSocial", "retornoEvento"]));
    let mut header = Header {
        xml_hash: hash.into(),
        semantic_hash: digest(node),
        kind,
        authority,
        event_id: meta.event_id.clone(),
        receipt: meta.actual_receipt.clone(),
        reference: meta.referenced_receipt.clone(),
        response: meta.response.clone(),
        retification: meta.retification.clone(),
        cpf: cpf.and_then(|node| IdentifierKind::Cpf.normalize(identifier_text(node, "cpfTrab")?)),
        competence: field(scope, "perApur"),
        assessment: field(scope, "indApuracao"),
        guide: if meta.employer_type.as_deref() == Some("2") {
            field(ide, "indGuia")
        } else {
            None
        },
        issue: None,
    };
    if header
        .authority
        .as_ref()
        .is_none_or(|a| !a.environment.bytes().all(|b| b.is_ascii_digit()))
    {
        header.issue = Some("invalid_employer_or_environment".into());
    } else if receipt
        .and_then(|node| node.attribute("Id"))
        .is_some_and(|id| id != meta.event_id)
        || receipt
            .and_then(|node| child(node, "ideEmpregador"))
            .is_some_and(|node| {
                employer_number(node) != meta.employer_number
                    || field(Some(node), "tpInsc") != meta.employer_type
            })
    {
        header.issue = Some("receipt_identity_mismatch".into());
    } else if (cpf.is_some() && header.cpf.is_none())
        || (kind == Kind::Remuneration
            && (header.cpf.is_none()
                || match (header.assessment.as_deref(), header.competence.as_deref()) {
                    (Some("1"), Some(period)) => !is_month(period),
                    (Some("2"), Some(year)) => {
                        year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit())
                    }
                    _ => true,
                }
                || !matches!(header.retification.as_deref(), Some("1" | "2"))))
    {
        header.issue = Some("invalid_declaration_scope".into());
    }
    let lines = match kind {
        Kind::Remuneration if header.issue.is_none() => match normalize(node, receipt, &header) {
            Ok(lines) => lines,
            Err(_) => {
                header.issue = Some("invalid_remuneration_items".into());
                Vec::new()
            }
        },
        _ => Vec::new(),
    };
    let dependencies = header.dependencies();
    Some(BusinessDocument {
        header,
        dependencies,
        lines,
    })
}

// Hash the submitted event independent of namespace prefixes, attribute order
// and pretty-printing. Signatures remain available in the retained source.
pub(crate) fn digest(node: Node<'_, '_>) -> String {
    let mut digest = Sha256::new();
    fn write(digest: &mut Sha256, value: &str) {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    let mut open = Vec::new();
    for descendant in node.descendants() {
        while open
            .last()
            .is_some_and(|parent| Some(*parent) != descendant.parent())
        {
            open.pop();
            digest.update(b">");
        }
        if descendant.is_element() {
            open.push(descendant);
            digest.update(b"<");
            write(&mut digest, descendant.tag_name().namespace().unwrap_or(""));
            write(&mut digest, descendant.tag_name().name());
            let mut attributes: Vec<_> = descendant
                .attributes()
                .map(|a| (a.namespace(), a.name(), a.value()))
                .collect();
            attributes.sort_unstable();
            for (namespace, name, value) in attributes {
                digest.update(b"@");
                write(&mut digest, namespace.unwrap_or(""));
                write(&mut digest, name);
                write(&mut digest, value);
            }
        } else if descendant.is_text() {
            if let Some(text) = descendant
                .text()
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                digest.update(b"T");
                let normalized = descendant
                    .parent()
                    .and_then(|parent| normalized_identity_text(parent, text));
                write(&mut digest, normalized.as_deref().unwrap_or(text));
            }
        }
    }
    for _ in open {
        digest.update(b">");
    }
    format!("{:x}", digest.finalize())
}

fn normalized_identity_text(node: Node<'_, '_>, text: &str) -> Option<String> {
    let group = node.parent()?;
    match node.tag_name().name() {
        "cpfTrab" if group.has_tag_name("ideTrabalhador") => IdentifierKind::Cpf.normalize(text),
        "nrInsc" if group.has_tag_name("ideEmpregador") => {
            normalize_esocial_employer(identifier_text(group, "tpInsc")?.trim(), text)
        }
        "nrInsc" if group.has_tag_name("ideEstabLot") => {
            IdentifierKind::establishment(identifier_text(group, "tpInsc")?.trim())?.normalize(text)
        }
        _ => None,
    }
}

pub fn is_month(period: &str) -> bool {
    period.split_once('-').is_some_and(|(year, month)| {
        year.len() == 4
            && year != "0000"
            && year.bytes().all(|b| b.is_ascii_digit())
            && ("01"..="12").contains(&month)
            && month.len() == 2
            && month.bytes().all(|b| b.is_ascii_digit())
    })
}

fn children<'a, 'i>(node: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |node| node.has_tag_name(tag))
}

type Natures = BTreeMap<(String, String), BTreeSet<String>>;

fn normalize(
    node: Node<'_, '_>,
    receipt: Option<Node<'_, '_>>,
    header: &Header,
) -> Result<Vec<Line>> {
    let mut natures = Natures::new();
    if let Some(recibo) = receipt.and_then(|node| child(node, "recibo")) {
        for rubric in children(recibo, "rubricas").flat_map(|group| children(group, "rubrica")) {
            if let (Some(code), Some(table), Some(nature)) = (
                rubric.attribute("cdR"),
                rubric.attribute("idT"),
                rubric.attribute("ntR"),
            ) {
                if [code, table, nature]
                    .iter()
                    .all(|value| !value.is_empty() && value.len() <= 128)
                {
                    natures
                        .entry((code.into(), table.into()))
                        .or_default()
                        .insert(nature.into());
                }
            }
        }
    }
    ensure!(
        natures.values().all(|found| found.len() <= 16),
        "too many nature variants"
    );
    let mut lines = Vec::new();
    for demo in children(node, "dmDev") {
        for per in children(demo, "infoPerApur") {
            let kind = if header.assessment.as_deref() == Some("2") {
                "annual"
            } else {
                "monthly"
            };
            append(
                &mut lines,
                demo,
                per,
                "remunPerApur",
                kind,
                header.competence.as_deref().context("missing period")?,
                &natures,
            )?;
        }
        for per in children(demo, "infoPerAnt")
            .flat_map(|info| children(info, "ideADC"))
            .flat_map(|adc| children(adc, "idePeriodo"))
        {
            let period = field(Some(per), "perRef").context("missing prior reference")?;
            append(
                &mut lines,
                demo,
                per,
                "remunPerAnt",
                "prior",
                &period,
                &natures,
            )?;
        }
    }
    ensure!(!lines.is_empty(), "no remuneration items");
    Ok(lines)
}

fn append(
    lines: &mut Vec<Line>,
    demo: Node<'_, '_>,
    period_node: Node<'_, '_>,
    contract: &'static str,
    period_kind: &'static str,
    period: &str,
    natures: &Natures,
) -> Result<()> {
    for workplace in children(period_node, "ideEstabLot") {
        let (establishment_kind, establishment_number) =
            if child(workplace, "tpInsc").is_some() || child(workplace, "nrInsc").is_some() {
                let kind = identifier_text(workplace, "tpInsc")
                    .context("invalid establishment type")?
                    .trim();
                let number = identifier_text(workplace, "nrInsc")
                    .and_then(|number| IdentifierKind::establishment(kind)?.normalize(number))
                    .context("invalid establishment number")?;
                (Some(kind.to_owned()), Some(number))
            } else {
                (None, None)
            };
        for link in children(workplace, contract) {
            let category = field(Some(demo), "codCateg");
            let matricula = if child(link, "matricula").is_some() {
                let value = identifier_text(link, "matricula")
                    .context("invalid matricula")?
                    .trim();
                ensure!(
                    !value.is_empty()
                        && value.chars().count() <= 30
                        && !value.chars().any(char::is_control),
                    "invalid matricula"
                );
                Some(value.to_owned())
            } else {
                let succession = contract == "remunPerAnt"
                    && field(period_node.parent(), "remunSuc").as_deref() == Some("S");
                let conventional = category.as_deref().is_some_and(|category| {
                    category.parse::<u16>().is_ok_and(|code| {
                        matches!(code,
                        101..=108 | 111 | 301..=303 | 306 | 307 | 309 | 310 | 312 | 314)
                    })
                });
                ensure!(
                    !conventional || succession,
                    "missing matricula for employee category"
                );
                None
            };
            for item in children(link, "itensRemun") {
                let code = field(Some(item), "codRubr").context("missing rubric code")?;
                let rubric_table =
                    field(Some(item), "ideTabRubr").context("missing rubric table")?;
                let amount = number(item, "vrRubr")?.context("missing rubric amount")?;
                lines.push(Line {
                    period_kind,
                    period: period.into(),
                    matricula: matricula.clone(),
                    declaration_group: link.range().start,
                    category: category.clone(),
                    demonstrative: field(Some(demo), "ideDmDev"),
                    establishment_kind: establishment_kind.clone(),
                    establishment_number: establishment_number.clone(),
                    lotation: field(Some(workplace), "codLotacao"),
                    natures: natures
                        .get(&(code.clone(), rubric_table.clone()))
                        .cloned()
                        .unwrap_or_default(),
                    code,
                    rubric_table,
                    quantity: number(item, "qtdRubr")?,
                    amount,
                    factor: number(item, "fatorRubr")?,
                });
            }
        }
    }
    Ok(())
}

fn number(node: Node<'_, '_>, field: &'static str) -> Result<Option<Decimal>> {
    let mut fields = children(node, field);
    let Some(node) = fields.next() else {
        return Ok(None);
    };
    ensure!(
        fields.next().is_none() && !node.children().any(|value| value.is_element()),
        "invalid decimal field"
    );
    let value: String = node
        .children()
        .filter(|child| child.is_text())
        .filter_map(|node| node.text())
        .collect();
    Ok(Some(decimal(value.trim(), field)?.normalize()))
}

#[cfg(test)]
mod tests {
    use crate::ingestion;
    use std::io::Cursor;

    #[test]
    fn missing_and_malformed_matriculas_are_distinguished() {
        let fixture = include_str!("../../../fixtures/synthetic/monthly-remuneration.xml")
            .replace("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>")
            .replace(
                "<pay:idePeriodo>",
                "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
            );
        let scratch = tempfile::tempdir().unwrap();
        let parse = |category: &str, matricula: &str| {
            let xml = fixture
                .replace(
                    "<pay:dmDev>",
                    &format!("<pay:dmDev><pay:codCateg>{category}</pay:codCateg>"),
                )
                .replacen("<pay:matricula>9001</pay:matricula>", matricula, 1);
            let mut result = None;
            ingestion::index(
                Cursor::new(xml.as_bytes()),
                xml.len() as u64,
                scratch.path(),
                |doc, _| {
                    result = doc.business;
                    Ok(())
                },
            )
            .unwrap();
            result.unwrap()
        };
        let eligible = parse("741", "");
        assert!(eligible.header.issue.is_none());
        assert!(eligible.lines.iter().any(|line| line.matricula.is_none()));
        for event in [
            parse("101", ""),
            parse("741", "<pay:matricula> </pay:matricula>"),
        ] {
            assert_eq!(
                event.header.issue.as_deref(),
                Some("invalid_remuneration_items")
            );
            assert!(event.lines.is_empty());
        }
    }

    #[test]
    fn normalizes_distinct_relationships_and_keeps_unregistered_items() {
        let xml = include_str!("../../../fixtures/synthetic/monthly-remuneration.xml")
            .replacen(
                "<pay:ideEvento>",
                "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>",
                1,
            )
            .replace(
                "<pay:idePeriodo>",
                "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
            )
            .replace("<pay:matricula>9002</pay:matricula>", "");
        let directory = tempfile::tempdir().unwrap();
        ingestion::index(
            Cursor::new(xml.as_bytes()),
            xml.len() as u64,
            directory.path(),
            |doc, _| {
                let document = doc.business.unwrap();
                assert!(document.header.issue.is_none());
                assert!(document
                    .lines
                    .iter()
                    .any(|line| line.matricula.as_deref() == Some("9001")));
                assert!(document.lines.iter().any(|line| line.matricula.is_none()));
                assert!(document
                    .lines
                    .iter()
                    .any(|line| line.period_kind == "prior"));
                assert!(document
                    .lines
                    .iter()
                    .any(|line| line.code == "42" && line.quantity.is_some()));
                Ok(())
            },
        )
        .unwrap();
    }
    #[test]
    fn formatted_xml_matches_canonical_registry_identifiers() {
        let base = include_str!("../../../fixtures/synthetic/monthly-remuneration.xml")
            .replacen("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>", 1)
            .replace("<pay:idePeriodo>", "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>")
            .replace("<pay:ideEstabLot>", "<pay:ideEstabLot><pay:tpInsc>1</pay:tpInsc><pay:nrInsc>00A1B2C3D4E598</pay:nrInsc>")
            .replace(">00000000<", ">00A1B2C3<")
            .replace(">00000000000<", ">01234567890<");
        let masked = base
            .replace("00A1B2C3D4E598", "00.a1b.2c3/d4e5-98")
            .replace(">00A1B2C3<", ">00.a1b.2c3<")
            .replace("01234567890", "012.345.678-90");
        let directory = tempfile::tempdir().unwrap();
        let parse = |xml: &str| {
            let mut result = None;
            ingestion::index(
                Cursor::new(xml),
                xml.len() as u64,
                directory.path(),
                |doc, _| {
                    result = doc.business;
                    Ok(())
                },
            )
            .unwrap();
            result.unwrap()
        };
        let plain = parse(&base);
        let formatted = parse(&masked);
        assert!(formatted.header.issue.is_none());
        assert_eq!(formatted.header.semantic_hash, plain.header.semantic_hash);
        assert_eq!(formatted.header.cpf.as_deref(), Some("01234567890"));
        assert_eq!(formatted.header.authority.unwrap().number, "00A1B2C3");
        assert_eq!(
            formatted.lines[0].establishment_number.as_deref(),
            Some("00A1B2C3D4E598")
        );
        let invalid = parse(&masked.replace("012.345.678-90", "012.345@678-90"));
        assert!(invalid.header.cpf.is_none());
        assert!(invalid.header.issue.is_some());
    }
}

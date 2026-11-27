use crate::{
    business::digest,
    ingestion::{employer_number, identifier_text},
};
use anyhow::{bail, ensure, Context, Result};
use platform_core::identifier::IdentifierKind;
use roxmltree::Node;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Eq, PartialEq)]
pub(super) struct Employer {
    kind: String,
    number: String,
}

#[derive(Eq, PartialEq)]
pub(super) struct Worker {
    pub employer: Employer,
    pub cpf: String,
}

#[derive(Default, Eq, PartialEq)]
pub(super) struct Receipt {
    response: Option<u16>,
    pub number: Option<String>,
}

impl Receipt {
    pub fn accepted(&self) -> bool {
        matches!(self.response, Some(201 | 202)) && self.number.is_some()
    }

    pub fn rejected(&self) -> bool {
        matches!(self.response, Some(401..=411))
    }

    pub fn accepted_with_warning(&self) -> bool {
        self.response == Some(202)
    }
}

#[derive(Eq, PartialEq)]
pub(super) struct Remuneration {
    pub id: String,
    pub worker: Worker,
    pub original: bool,
    pub referenced_receipt: Option<String>,
    pub receipt: Receipt,
    payload_hash: String,
    // Some identifies the contract even when its current-period items are empty.
    pub selected: Option<SelectedRemuneration>,
}

#[derive(Default, Eq, PartialEq)]
pub(super) struct SelectedRemuneration {
    pub items: Vec<Item>,
    pub natures: Natures,
}

#[derive(Eq, PartialEq)]
pub(super) struct Item {
    pub code: String,
    pub table: String,
    pub quantity: Option<Decimal>,
    pub value: Decimal,
    pub factor: Option<Decimal>,
}

pub(super) struct Exclusion {
    pub employer: Employer,
    pub cpf: Option<String>,
    pub period: Option<String>,
    pub target_receipt: Option<String>,
    pub receipt: Receipt,
}

pub(super) enum Event {
    Remuneration(Remuneration),
    Exclusion(Exclusion),
}

pub(super) fn parse(
    root: Node<'_, '_>,
    competence: &str,
    matricula: &str,
) -> Result<Option<Event>> {
    if !root.has_tag_name("eSocial") {
        return Ok(None);
    }
    let (submitted, receipt) = match child(root, "retornoProcessamentoDownload") {
        Some(wrapper) => (
            path(wrapper, &["evento", "eSocial"]).context("missing submitted eSocial event")?,
            path(wrapper, &["recibo", "eSocial", "retornoEvento"]),
        ),
        None => (root, None),
    };
    let mut events = submitted
        .children()
        .filter(|node| node.has_tag_name("evtRemun") || node.has_tag_name("evtExclusao"));
    let Some(event) = events.next() else {
        return Ok(None);
    };
    ensure!(
        events.next().is_none(),
        "multiple submitted events in one XML entry"
    );

    if event.has_tag_name("evtRemun") {
        parse_remuneration(event, receipt, competence, matricula)
            .map(|event| event.map(Event::Remuneration))
    } else {
        parse_exclusion(event, receipt).map(|event| event.map(Event::Exclusion))
    }
}

fn parse_remuneration(
    event: Node<'_, '_>,
    receipt: Option<Node<'_, '_>>,
    competence: &str,
    matricula: &str,
) -> Result<Option<Remuneration>> {
    let assessment = child(event, "ideEvento").context("missing S-1200 ideEvento")?;
    let period = required(assessment, "perApur")?;
    match required(assessment, "indApuracao")? {
        "1" if period == competence => {}
        "1" | "2" => return Ok(None),
        _ => bail!("invalid S-1200 indApuracao"),
    }
    let original = match required(assessment, "indRetif")? {
        "1" => true,
        "2" => false,
        _ => bail!("invalid S-1200 indRetif"),
    };
    let referenced_receipt = text(assessment, "nrRecibo").map(str::to_owned);
    let id = event_id(event)?;
    let employer = parse_employer(event)?;
    let processed = parse_receipt(receipt, id, &employer)?;
    let worker = child(event, "ideTrabalhador").context("missing S-1200 ideTrabalhador")?;
    let cpf = parse_cpf(worker)?;

    let mut contracts = children(event, "dmDev")
        .flat_map(|dm| children(dm, "infoPerApur"))
        .flat_map(|period| children(period, "ideEstabLot"))
        .flat_map(|lot| children(lot, "remunPerApur"))
        .filter(|contract| text(*contract, "matricula") == Some(matricula))
        .peekable();
    let selected = if contracts.peek().is_none() {
        None
    } else if !original || !processed.accepted() {
        // The identity and receipt are enough to report validation errors.
        Some(SelectedRemuneration::default())
    } else {
        let items = contracts
            .flat_map(|contract| children(contract, "itensRemun"))
            .map(parse_item)
            .collect::<Result<Vec<_>>>()?;
        let natures = parse_natures(receipt, &items);
        Some(SelectedRemuneration { items, natures })
    };

    Ok(Some(Remuneration {
        id: id.to_owned(),
        worker: Worker { employer, cpf },
        original,
        referenced_receipt,
        receipt: processed,
        payload_hash: digest(event),
        selected,
    }))
}

fn parse_exclusion(
    event: Node<'_, '_>,
    receipt: Option<Node<'_, '_>>,
) -> Result<Option<Exclusion>> {
    let exclusion = child(event, "infoExclusao").context("missing S-3000 infoExclusao")?;
    if required(exclusion, "tpEvento")? != "S-1200" {
        return Ok(None);
    }
    let assessment = child(exclusion, "ideFolhaPagto");
    if assessment.and_then(|node| text(node, "indApuracao")) == Some("2") {
        return Ok(None);
    }
    let employer = parse_employer(event)?;
    let cpf = child(exclusion, "ideTrabalhador")
        .map(parse_cpf)
        .transpose()?;
    let period = assessment
        .and_then(|node| text(node, "perApur"))
        .map(str::to_owned);
    Ok(Some(Exclusion {
        receipt: parse_receipt(receipt, event_id(event)?, &employer)?,
        employer,
        cpf,
        period,
        target_receipt: text(exclusion, "nrRecEvt").map(str::to_owned),
    }))
}

fn event_id<'a>(event: Node<'a, '_>) -> Result<&'a str> {
    event
        .attribute("Id")
        .filter(|id| !id.is_empty())
        .context("missing submitted event Id")
}

fn parse_cpf(worker: Node<'_, '_>) -> Result<String> {
    identifier_text(worker, "cpfTrab")
        .and_then(|value| IdentifierKind::Cpf.normalize(value))
        .context("invalid worker CPF")
}

fn parse_employer(event: Node<'_, '_>) -> Result<Employer> {
    let employer = child(event, "ideEmpregador").context("missing ideEmpregador")?;
    Ok(Employer {
        kind: required(employer, "tpInsc")?.into(),
        number: employer_number(employer).context("invalid employer registration")?,
    })
}

fn parse_receipt(receipt: Option<Node<'_, '_>>, id: &str, employer: &Employer) -> Result<Receipt> {
    let Some(receipt) = receipt else {
        return Ok(Receipt::default());
    };
    if let Some(receipt_id) = receipt.attribute("Id") {
        ensure!(
            receipt_id == id,
            "processing receipt Id differs from submitted event Id"
        );
    }
    if child(receipt, "ideEmpregador").is_some() {
        ensure!(
            parse_employer(receipt)? == *employer,
            "processing receipt employer differs from submitted event employer"
        );
    }
    let response = child(receipt, "processamento")
        .map(|node| {
            required(node, "cdResposta")?
                .parse()
                .map_err(|_| anyhow::anyhow!("invalid processing response code"))
        })
        .transpose()?;
    Ok(Receipt {
        response,
        number: child(receipt, "recibo")
            .and_then(|node| text(node, "nrRecibo"))
            .map(str::to_owned),
    })
}

type Natures = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

fn parse_natures(receipt: Option<Node<'_, '_>>, items: &[Item]) -> Natures {
    let selected: BTreeSet<_> = items
        .iter()
        .map(|item| (item.code.as_str(), item.table.as_str()))
        .collect();
    let mut natures = Natures::new();
    if let Some(receipt) = receipt.and_then(|node| child(node, "recibo")) {
        for rubric in children(receipt, "rubricas").flat_map(|node| children(node, "rubrica")) {
            if let (Some(code), Some(table), Some(nature)) = (
                rubric.attribute("cdR"),
                rubric.attribute("idT"),
                rubric.attribute("ntR"),
            ) {
                if selected.contains(&(code, table)) && !nature.is_empty() {
                    natures
                        .entry(code.into())
                        .or_default()
                        .entry(table.into())
                        .or_default()
                        .insert(nature.into());
                }
            }
        }
    }
    natures
}

fn parse_item(item: Node<'_, '_>) -> Result<Item> {
    let code = required(item, "codRubr")?;
    let table = required(item, "ideTabRubr")?;
    let value = optional_decimal(item, "vrRubr")?.context("missing vrRubr")?;
    Ok(Item {
        code: code.into(),
        table: table.into(),
        quantity: optional_decimal(item, "qtdRubr")?,
        value,
        factor: optional_decimal(item, "fatorRubr")?,
    })
}

fn optional_decimal(item: Node<'_, '_>, name: &'static str) -> Result<Option<Decimal>> {
    let mut fields = children(item, name);
    let Some(node) = fields.next() else {
        return Ok(None);
    };
    ensure!(fields.next().is_none(), "duplicate {name}");
    let mut content = node
        .children()
        .filter(|part| part.is_text() || part.is_element());
    let value = content
        .next()
        .filter(|part| part.is_text())
        .and_then(|part| part.text());
    ensure!(content.next().is_none(), "invalid decimal in {name}");
    decimal(value.unwrap_or_default().trim(), name).map(Some)
}

pub(crate) fn decimal(value: &str, field: &'static str) -> Result<Decimal> {
    // Decimal's parser also accepts underscores, which XML decimals cannot contain.
    ensure!(!value.contains('_'), "invalid decimal in {field}");
    Decimal::from_str_exact(value).map_err(|_| anyhow::anyhow!("invalid decimal in {field}"))
}

fn path<'a, 'input>(node: Node<'a, 'input>, route: &[&'static str]) -> Option<Node<'a, 'input>> {
    route.iter().try_fold(node, |node, name| child(node, name))
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &'static str) -> Option<Node<'a, 'input>> {
    children(node, name).next()
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |child| child.has_tag_name(name))
}

fn text<'a>(node: Node<'a, '_>, name: &'static str) -> Option<&'a str> {
    child(node, name)?
        .text()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn required<'a>(node: Node<'a, '_>, name: &'static str) -> Result<&'a str> {
    text(node, name).with_context(|| format!("missing or empty {name}"))
}

use crate::{
    model::Decimal,
    registry::{Field, Issue, Status, WorkerInput},
};
use anyhow::{bail, ensure, Context, Result};
use calamine::{open_workbook_from_rs, Data, DataType, Reader, Xlsx};
use chrono::NaiveDate;
use platform_core::{identifier::IdentifierKind, registry::Registration};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

pub const MAX_WORKBOOK: usize = 8 * 1024 * 1024;
pub const MAX_ROWS: usize = 500;
const MAX_COLUMNS: usize = 160;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
const MAX_ENTRY: u64 = 12 * 1024 * 1024;
pub const MAX_FIELD_BYTES: usize = 300;

#[derive(Clone, Debug)]
pub struct ParsedRow {
    pub row: usize,
    pub input: WorkerInput,
    pub issues: Vec<Issue>,
}

#[derive(Clone)]
pub struct Worker {
    pub employer: Registration,
    pub establishment: Option<Registration>,
    pub cpf: String,
    pub name: Option<String>,
    pub birth: Option<NaiveDate>,
    pub matricula: Option<String>,
    pub admission: Option<NaiveDate>,
    pub termination: Option<NaiveDate>,
    pub effective: Option<NaiveDate>,
    pub observed: Option<NaiveDate>,
    pub salary: Option<Decimal>,
    pub hours: Option<Decimal>,
    pub details: BTreeMap<Field, String>,
    pub suggested: Status,
}

pub fn parse(bytes: &[u8]) -> Result<Vec<ParsedRow>> {
    preflight(bytes)?;
    let mut book: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes))
        .map_err(|_| anyhow::anyhow!("Planilha XLSX inválida ou protegida."))?;
    let mut selected = None;
    let mut best = (0, Field::REQUIRED_HEADERS.to_vec());
    for name in book.sheet_names().to_vec() {
        let sheet = book
            .worksheet_range(&name)
            .map_err(|_| anyhow::anyhow!("Não foi possível ler uma aba do XLSX."))?;
        ensure!(
            sheet.height() <= MAX_ROWS + 20 && sheet.width() <= MAX_COLUMNS,
            "Dimensões da planilha excedem o limite."
        );
        for (index, cells) in sheet.rows().take(20).enumerate() {
            let mut columns = BTreeMap::new();
            let mut duplicate = None;
            for (column, cell) in cells.iter().enumerate() {
                if let Some(label) = cell.get_string() {
                    if let Some(field) = Field::ALL
                        .iter()
                        .copied()
                        .find(|field| header(field.label()) == header(label))
                    {
                        if columns.insert(field, column).is_some() {
                            duplicate = Some(field);
                        }
                    }
                }
            }
            let missing: Vec<_> = Field::REQUIRED_HEADERS
                .iter()
                .copied()
                .filter(|field| !columns.contains_key(field))
                .collect();
            let score = Field::REQUIRED_HEADERS.len() - missing.len();
            if score > best.0 {
                best = (score, missing.clone());
            }
            if !missing.is_empty() {
                continue;
            }
            if let Some(field) = duplicate {
                bail!("Cabeçalho duplicado: {}.", field.label());
            }
            ensure!(
                selected.is_none(),
                "Mais de um cabeçalho de trabalhadores foi encontrado."
            );
            let start = sheet.start().map_or(0, |(row, _)| row as usize);
            let mut rows = Vec::new();
            for (offset, cells) in sheet.rows().enumerate().skip(index + 1) {
                if columns.values().all(|column| cells[*column].is_empty()) {
                    continue;
                }
                let mut row = ParsedRow {
                    row: start + offset + 1,
                    input: WorkerInput::default(),
                    issues: Vec::new(),
                };
                for (&field, &column) in &columns {
                    let cell = &cells[column];
                    if cell.is_empty() {
                        continue;
                    }
                    match cell_text(cell, field) {
                        Some(value) if value.len() <= MAX_FIELD_BYTES => {
                            row.input.fields.insert(field, value);
                        }
                        _ => row.issues.push(issue(
                            field,
                            "Célula ambígua ou inválida. Informe o valor original.",
                        )),
                    }
                }
                normalize_review_identifiers(&mut row.input);
                rows.push(row);
                ensure!(
                    rows.len() <= MAX_ROWS,
                    "A planilha excede o limite de trabalhadores."
                );
            }
            selected = Some(rows);
        }
    }
    let rows = selected.with_context(|| {
        format!(
            "Colunas obrigatórias ausentes: {}.",
            best.1
                .iter()
                .map(|field| field.label())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    ensure!(!rows.is_empty(), "A planilha não contém trabalhadores.");
    Ok(rows)
}

pub(crate) fn header(value: &str) -> String {
    value
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn cell_text(cell: &Data, field: Field) -> Option<String> {
    if let Some(value) = cell.get_string() {
        return Some(if field.is_tax_identifier() {
            value.to_owned()
        } else {
            value.trim().to_owned()
        });
    }
    if field.is_date() {
        return cell.as_date().map(|date| date.to_string());
    }
    let text = match cell {
        Data::Int(value) => value.to_string(),
        Data::Float(value) if value.is_finite() => value.to_string(),
        _ => return None,
    };
    if !field.is_identifier() {
        return Some(text);
    }
    let width = match field {
        Field::Cpf => 11,
        Field::EmployerNumber => {
            return (matches!(text.len(), 8 | 11) && digits(&text)).then_some(text)
        }
        Field::EstablishmentNumber => {
            return (matches!(text.len(), 12 | 14) && digits(&text)).then_some(text)
        }
        Field::Occupation => 6,
        Field::Category => 3,
        Field::EmployerKind | Field::EstablishmentKind => 1,
        _ => return None, // Numeric matrícula and optional codes can have significant leading zeros.
    };
    (text.len() == width && digits(&text)).then_some(text)
}

pub(crate) fn preflight(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() <= MAX_WORKBOOK,
        "O XLSX excede o limite de 8 MiB."
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| anyhow::anyhow!("Arquivo XLSX inválido ou protegido."))?;
    ensure!(zip.len() <= 128, "O XLSX contém entradas demais.");
    let mut expanded = 0;
    let mut names = BTreeSet::new();
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|_| anyhow::anyhow!("O XLSX está corrompido ou protegido."))?;
        let name = entry.name().to_owned();
        ensure!(
            entry.enclosed_name().is_some() && names.insert(name.clone()),
            "Entradas inválidas ou duplicadas no XLSX."
        );
        let cap = MAX_ENTRY.min(MAX_EXPANDED.saturating_sub(expanded));
        ensure!(entry.size() <= cap, "A expansão do XLSX excede o limite.");
        let mut content = Vec::new();
        entry
            .by_ref()
            .take(cap + 1)
            .read_to_end(&mut content)
            .map_err(|_| anyhow::anyhow!("O XLSX está corrompido ou protegido."))?;
        ensure!(
            content.len() as u64 <= cap,
            "A expansão do XLSX excede o limite."
        );
        expanded += content.len() as u64;
        let lower = name.to_ascii_lowercase();
        ensure!(
            !lower.contains("vbaproject") && !lower.starts_with("xl/externallinks/"),
            "Macros e vínculos externos não são aceitos."
        );
        if lower.ends_with(".xml") || lower.ends_with(".rels") {
            let xml = std::str::from_utf8(&content)
                .map_err(|_| anyhow::anyhow!("O XLSX contém XML inválido."))?;
            let doc = roxmltree::Document::parse(xml)
                .map_err(|_| anyhow::anyhow!("O XLSX contém XML inválido."))?;
            let root = doc.root_element();
            if lower.ends_with(".rels") {
                ensure!(
                    !root.children().any(|node| node
                        .attribute("TargetMode")
                        .is_some_and(|mode| mode.eq_ignore_ascii_case("external"))),
                    "Vínculos externos não são aceitos."
                );
            }
            if root.has_tag_name("worksheet") {
                ensure!(
                    root.descendants()
                        .filter(|node| node.has_tag_name("row"))
                        .take(MAX_ROWS + 21)
                        .count()
                        <= MAX_ROWS + 20,
                    "A planilha excede o limite de linhas."
                );
                for node in root.descendants() {
                    if node.has_tag_name("f") {
                        bail!("Fórmulas em células não são aceitas na relação.");
                    }
                    if node.has_tag_name("c") || node.has_tag_name("dimension") {
                        if let Some(reference) =
                            node.attribute("r").or_else(|| node.attribute("ref"))
                        {
                            ensure!(
                                reference.split(':').all(cell_in_bounds),
                                "Dimensões da planilha excedem o limite."
                            );
                        }
                    }
                    if node.has_tag_name("row") {
                        ensure!(
                            node.children()
                                .filter(|cell| cell.has_tag_name("c"))
                                .take(MAX_COLUMNS + 1)
                                .count()
                                <= MAX_COLUMNS,
                            "Dimensões da planilha excedem o limite."
                        );
                        ensure!(
                            node.attribute("r").is_none_or(|row| row
                                .parse::<usize>()
                                .is_ok_and(|n| (1..=MAX_ROWS + 20).contains(&n))),
                            "A planilha excede o limite de linhas."
                        );
                    }
                }
            }
        }
    }
    ensure!(
        names.contains("[Content_Types].xml") && names.contains("xl/workbook.xml"),
        "Selecione uma planilha XLSX."
    );
    Ok(())
}

fn cell_in_bounds(reference: &str) -> bool {
    let letters = reference.bytes().take_while(u8::is_ascii_uppercase).count();
    if !(1..=3).contains(&letters) {
        return false;
    }
    let column = reference
        .bytes()
        .take(letters)
        .fold(0, |value, c| value * 26 + usize::from(c - b'A' + 1));
    column <= MAX_COLUMNS
        && reference[letters..]
            .parse::<usize>()
            .is_ok_and(|row| (1..=MAX_ROWS + 20).contains(&row))
}

fn digits(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn registration(kind: &str, number: &str, employer: bool) -> Option<Registration> {
    let kind: String = match header(kind).as_str() {
        "cnpj" => "1".into(),
        "cpf" => "2".into(),
        "caepf" => "3".into(),
        "cno" => "4".into(),
        _ => kind.trim().into(),
    };
    let identifier = if employer {
        IdentifierKind::employer(&kind)
    } else {
        IdentifierKind::establishment(&kind)
    }?;
    Some(Registration {
        kind,
        number: identifier.normalize(number)?,
    })
}

/// Normalize valid fields for the preview. Keep invalid source text visible for correction.
pub fn normalize_review_identifiers(input: &mut WorkerInput) {
    for (kind, number, employer) in [
        (Field::EmployerKind, Field::EmployerNumber, true),
        (Field::EstablishmentKind, Field::EstablishmentNumber, false),
    ] {
        if let Some(parsed) = registration(input.get(kind), input.get(number), employer) {
            input.fields.insert(kind, parsed.kind);
            input.fields.insert(number, parsed.number);
        }
    }
    if let Some(cpf) = IdentifierKind::Cpf.normalize(input.get(Field::Cpf)) {
        input.fields.insert(Field::Cpf, cpf);
    }
}

pub fn date(value: &str) -> Option<NaiveDate> {
    ["%d-%m-%Y", "%Y-%m-%d"]
        .into_iter()
        .find_map(|format| NaiveDate::parse_from_str(value, format).ok())
}

fn issue(field: Field, message: &str) -> Issue {
    Issue {
        field,
        message: message.into(),
    }
}

pub fn validate(input: &WorkerInput) -> std::result::Result<Worker, Vec<Issue>> {
    use Field::*;
    let mut issues = Vec::new();
    let mut dates = BTreeMap::new();
    let mut amounts = BTreeMap::new();
    let mut details = BTreeMap::new();
    for (&field, value) in &input.fields {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if value.len() > MAX_FIELD_BYTES
            || value.chars().any(|ch| {
                ch.is_control()
                    && !(field.is_tax_identifier() && platform_core::identifier::is_spacing(ch))
            })
        {
            issues.push(issue(field, "Texto inválido ou longo demais."));
            continue;
        }
        if field.is_date() {
            if let Some(parsed) = date(value) {
                dates.insert(field, parsed);
            } else {
                issues.push(issue(field, "Informe uma data válida."));
            }
        }
        if matches!(field, WeeklyHours | Salary) {
            match Decimal::from_str_exact(&value.replace(',', ".")) {
                Ok(parsed)
                    if !value.contains('_')
                        && !parsed.is_sign_negative()
                        && (field == Salary || parsed <= Decimal::from(168)) =>
                {
                    amounts.insert(field, parsed.normalize());
                }
                _ => issues.push(issue(field, "Informe um número decimal válido.")),
            }
        }
        if field == Occupation && (value.len() != 6 || !digits(value)) {
            issues.push(issue(field, "O CBO deve ter seis dígitos."));
        }
        if matches!(
            field,
            Job | Occupation
                | Category
                | PaymentCode
                | PaymentUnit
                | TransferDate
                | Reinstatement
                | TerminationReason
                | ContractDate
                | EffectiveDate
                | RegistrationDate
        ) {
            details.insert(
                field,
                dates
                    .get(&field)
                    .map_or_else(|| value.into(), ToString::to_string),
            );
        }
    }
    let employer = registration(input.get(EmployerKind), input.get(EmployerNumber), true);
    let establishment = registration(
        input.get(EstablishmentKind),
        input.get(EstablishmentNumber),
        false,
    );
    if employer.is_none() {
        issues.push(issue(EmployerNumber, "Inscrição do empregador inválida."));
    }
    if establishment.is_none()
        && (!input.get(EstablishmentKind).is_empty() || !input.get(EstablishmentNumber).is_empty())
    {
        issues.push(issue(
            EstablishmentNumber,
            "Inscrição do estabelecimento inválida.",
        ));
    }
    let cpf = IdentifierKind::Cpf.normalize(input.get(Cpf));
    if cpf.is_none() {
        issues.push(issue(Cpf, "O CPF deve ter onze dígitos."));
    }
    let matricula = input.get(Matricula);
    if matricula.chars().count() > 30 {
        issues.push(issue(
            Matricula,
            "Informe uma matrícula de até 30 caracteres.",
        ));
    }
    let admission = dates.get(&Admission).copied();
    let termination = dates.get(&Termination).copied();
    if matches!((admission, termination), (Some(a), Some(t)) if t < a) {
        issues.push(issue(
            Termination,
            "A data de desligamento antecede a admissão.",
        ));
    }
    if !issues.is_empty() {
        return Err(issues);
    }
    let reinstated =
        matches!((termination, dates.get(&Reinstatement)), (Some(t), Some(r)) if *r >= t);
    let suggested = if termination.is_some() && !reinstated {
        Status::Terminated
    } else if admission.is_some() {
        Status::Active
    } else {
        Status::Undefined
    };
    let name = input.get(Name);
    Ok(Worker {
        employer: employer.unwrap(),
        establishment,
        cpf: cpf.unwrap(),
        matricula: (!matricula.is_empty()).then(|| matricula.to_owned()),
        name: (!name.is_empty()).then(|| name.into()),
        birth: dates.get(&BirthDate).copied(),
        admission,
        termination,
        effective: dates.get(&EffectiveDate).copied(),
        observed: dates
            .get(&ContractDate)
            .or_else(|| dates.get(&RegistrationDate))
            .copied(),
        salary: amounts.get(&Salary).copied(),
        hours: amounts.get(&WeeklyHours).copied(),
        details,
        suggested,
    })
}

#[cfg(test)]
mod tests;

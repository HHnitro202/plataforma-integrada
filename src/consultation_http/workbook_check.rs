//! Read-only local validation of workbook cells against one consultation snapshot.
use super::{repository, validate};
use anyhow::{ensure, Context, Result};
use calamine::{open_workbook, Data, DataType, Reader, Xlsx};
use module_esocial::{consultation::*, model::Decimal};
use platform_core::identifier::IdentifierKind;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
mod workbook_summary;

#[derive(Clone, Copy, Debug, Default)]
struct Cells {
    original_quantity: Option<Decimal>,
    original_value: Decimal,
    hours: Decimal,
    value: Decimal,
}

#[derive(Default)]
struct WorkerSheet {
    number: usize,
    name: String,
    rows: BTreeMap<(String, String), (usize, Cells)>,
    subtotals: BTreeMap<String, (usize, [Decimal; 2])>,
    accumulated: Option<(usize, [Decimal; 2])>,
    coverage: BTreeMap<(String, String), BTreeSet<String>>,
    considered_cells: Vec<(u32, u32)>,
}

struct Workbook {
    workers: BTreeMap<String, WorkerSheet>,
    summary: workbook_summary::Summaries,
    formulas: Vec<String>,
}

fn header(cell: &Data) -> String {
    cell.as_string()
        .unwrap_or_default()
        .to_lowercase()
        .replace(['(', ')', '.'], " ")
        .replace("r$", " ")
        .chars()
        .map(|c| match c {
            'á' | 'ã' | 'â' | 'à' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn columns(row: &[Data]) -> Option<[usize; 6]> {
    let fields = row.iter().map(header).collect::<Vec<_>>();
    let position = |aliases: &[&str]| {
        fields
            .iter()
            .position(|value| aliases.contains(&value.as_str()))
    };
    Some([
        position(&["competencia", "mes", "periodo", "perapur"])?,
        position(&[
            "codigo",
            "codigo da rubrica",
            "codigo rubrica",
            "cod rubrica",
            "cod da rubrica",
            "codrubr",
            "rubrica",
        ])?,
        position(&[
            "quantidade original",
            "quantidade bruta",
            "qtdrubr",
            "qtd original",
            "horas originais",
            "horas",
            "qtd",
        ])?,
        position(&["valor original", "valor bruto", "vrrubr", "valor"])?,
        position(&[
            "horas consideradas",
            "quantidade considerada",
            "qtd considerada",
        ])?,
        position(&["valor considerado", "valor de horas extras"])?,
    ])
}

fn month(cell: &Data) -> Option<String> {
    if let Some(date) = cell.as_date() {
        return Some(date.format("%Y-%m").to_string());
    }
    let text = cell.as_string()?;
    let text = text.trim();
    let normalized = if let Some((part, year)) = text.split_once('/') {
        format!("{year}-{:02}", part.parse::<u32>().ok()?)
    } else {
        text.to_owned()
    };
    module_esocial::business::is_month(&normalized).then_some(normalized)
}

fn number(cell: &Data) -> Result<Option<Decimal>> {
    if matches!(cell, Data::Empty) {
        return Ok(None);
    }
    let text = cell.as_string().context("Not a numeric workbook cell")?;
    let value = text.trim().trim_start_matches("R$").trim();
    if value.is_empty() || value == "—" || value == "-" {
        return Ok(None);
    }
    let value = if value.contains(',') {
        value.replace('.', "").replace(',', ".")
    } else {
        value.into()
    };
    Decimal::from_str_exact(&value)
        .or_else(|_| Decimal::from_scientific(&value))
        .map(Some)
        .map_err(|_| anyhow::anyhow!("Invalid workbook number"))
}

fn worker_identity(rows: &[&[Data]], direct: Option<&str>) -> Option<String> {
    direct
        .and_then(|value| IdentifierKind::Cpf.normalize(value))
        .or_else(|| {
            rows.iter()
                .flat_map(|row| {
                    row.iter().enumerate().filter_map(|(index, cell)| {
                        let text = cell.as_string()?;
                        let embedded = text.split_once(':').and_then(|(label, cpf)| {
                            label.trim().eq_ignore_ascii_case("CPF").then_some(cpf)
                        });
                        if let Some(cpf) =
                            embedded.and_then(|value| IdentifierKind::Cpf.normalize(value.trim()))
                        {
                            return Some(cpf);
                        }
                        if header(cell) != "cpf" {
                            return None;
                        }
                        IdentifierKind::Cpf.normalize(&row.get(index + 1)?.as_string()?)
                    })
                })
                .next()
        })
}

fn worker_sheet(
    rows: &[&[Data]],
    offset: usize,
    number: usize,
    mapped: Option<&str>,
) -> Result<Option<(String, WorkerSheet)>> {
    let Some((index, indices)) = rows
        .iter()
        .enumerate()
        .find_map(|(index, row)| columns(row).map(|columns| (index, columns)))
    else {
        return Ok(None);
    };
    let cpf_column = rows[index].iter().position(|cell| header(cell) == "cpf");
    let table_column = rows[index]
        .iter()
        .position(|cell| matches!(header(cell).as_str(), "tabela" | "tabela da rubrica"));
    let coverage_column = rows[index]
        .iter()
        .position(|cell| header(cell) == "cobertura");
    let mut identities = BTreeSet::new();
    let mut cpf = worker_identity(&rows[..index], mapped);
    let mut sheet = WorkerSheet {
        number,
        ..WorkerSheet::default()
    };
    let get = |row: &[Data], col| row.get(col).cloned().unwrap_or(Data::Empty);
    for (index0, row) in rows.iter().enumerate().skip(index + 1) {
        let row_number = offset + index0 + 1;
        let [period, code, quantity, original, hours, value] = indices.map(|col| get(row, col));
        let read = |cell| number_cell(cell, number, row_number);
        let code_label = header(&code);
        let period_label = header(&period);
        let description_label = row
            .iter()
            .take(3)
            .map(header)
            .find(|text| text.starts_with("subtotal") || text.starts_with("total"));
        let total_kind = description_label.as_deref().unwrap_or("");
        let total_label = |label: &str| {
            label == "total" || label.starts_with("total ") || label.starts_with("subtotal")
        };
        if total_label(&code_label)
            || total_label(&period_label)
            || (matches!(code, Data::Empty) && total_label(total_kind))
        {
            let cached = [read(&value)?, read(&hours)?];
            if let [Some(value), Some(hours)] = cached {
                if let Some(period) = month(&period) {
                    ensure!(
                        sheet
                            .subtotals
                            .insert(period, (row_number, [value, hours]))
                            .is_none(),
                        "Duplicate cached subtotal on sheet {number}, row {row_number}"
                    );
                } else if !code_label.starts_with("subtotal")
                    && !period_label.starts_with("subtotal")
                    && !total_kind.starts_with("subtotal")
                {
                    ensure!(
                        sheet
                            .accumulated
                            .replace((row_number, [value, hours]))
                            .is_none(),
                        "Duplicate cached total on sheet {number}, row {row_number}"
                    );
                }
            }
            continue;
        }
        let Some(period) = month(&period) else {
            continue;
        };
        let Some(code) = code.as_string().filter(|text| !text.trim().is_empty()) else {
            continue;
        };
        if let Some(column) = cpf_column {
            if let Some(new) = get(row, column)
                .as_string()
                .and_then(|id| IdentifierKind::Cpf.normalize(&id))
            {
                ensure!(
                    cpf.as_ref().is_none_or(|current| *current == new),
                    "Worker changed inside sheet {number}, row {row_number}"
                );
                cpf = Some(new);
            }
        }
        let cells = Cells {
            original_quantity: read(&quantity)?,
            original_value: read(&original)?.context(format!(
                "Missing original value on sheet {number}, row {row_number}"
            ))?,
            hours: read(&hours)?.context(format!(
                "Missing considered quantity on sheet {number}, row {row_number}"
            ))?,
            value: read(&value)?.context(format!(
                "Missing considered value on sheet {number}, row {row_number}"
            ))?,
        };
        let table = table_column
            .and_then(|column| get(row, column).as_string())
            .unwrap_or_default();
        let key = (period.clone(), code.trim().to_owned());
        ensure!(
            identities.insert((key.clone(), table)),
            "Duplicate competence and rubric identity on sheet {number}, row {row_number}"
        );
        let entry = sheet
            .rows
            .entry(key.clone())
            .or_insert((row_number, Cells::default()));
        entry.1.accumulate(cells);
        if let Some(text) = coverage_column.and_then(|column| get(row, column).as_string()) {
            sheet.coverage.entry(key).or_default().insert(text);
        }
        sheet.considered_cells.extend(
            [indices[4], indices[5]].map(|column| ((row_number - 1) as u32, column as u32)),
        );
    }
    if sheet.rows.is_empty() {
        return Ok(None);
    }
    Ok(Some((
        cpf.context(format!(
            "No CPF for worker sheet {number}. Supply the local sheet-to-CPF mapping"
        ))?,
        sheet,
    )))
}

impl Cells {
    fn accumulate(&mut self, other: Self) {
        if let Some(quantity) = other.original_quantity {
            self.original_quantity = Some(self.original_quantity.unwrap_or_default() + quantity);
        }
        self.original_value += other.original_value;
        self.hours += other.hours;
        self.value += other.value;
    }

    fn detail(line: &DetailLine) -> Self {
        Self {
            original_quantity: line.raw_quantity,
            original_value: line.raw_value,
            hours: line.figures.hours,
            value: line.figures.value,
        }
    }
}

fn number_cell(cell: &Data, sheet: usize, row: usize) -> Result<Option<Decimal>> {
    number(cell).with_context(|| format!("Invalid payroll cell on sheet {sheet}, row {row}"))
}

fn workbook(path: &Path, mapping: Option<&Path>, generated: bool) -> Result<Workbook> {
    let file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("Cannot open reference workbook: {}", error.kind()))?;
    ensure!(
        file.metadata()?.len() <= 32 * 1024 * 1024,
        "Reference workbook exceeds 32 MiB"
    );
    let mut archive =
        zip::ZipArchive::new(file).context("Reference workbook is not a valid XLSX archive")?;
    ensure!(
        archive.len() <= 2_048,
        "Reference workbook contains too many package entries"
    );
    let mut expanded = 0_u64;
    for index in 0..archive.len() {
        expanded = expanded.saturating_add(archive.by_index_raw(index)?.size());
    }
    ensure!(
        expanded <= 256 * 1024 * 1024,
        "Reference workbook exceeds the expansion limit"
    );
    let mapping = mapping
        .map(std::fs::read_to_string)
        .transpose()
        .context("Cannot read the workbook sheet mapping")?;
    let mut ids: BTreeMap<usize, &str> = BTreeMap::new();
    if let Some(mapping) = mapping.as_deref() {
        for (index, line) in mapping.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let (sheet, cpf) = line
                .split_once('\t')
                .context(format!("Invalid mapping line {}", index + 1))?;
            let sheet = sheet
                .parse::<usize>()
                .context("Use worksheet numbers starting at one")?;
            ensure!(
                sheet > 0
                    && IdentifierKind::Cpf.normalize(cpf).is_some()
                    && ids.insert(sheet, cpf).is_none(),
                "Invalid or duplicate workbook mapping line {}",
                index + 1
            );
        }
    }
    let mut xlsx: Xlsx<_> =
        open_workbook(path).map_err(|_| anyhow::anyhow!("Cannot read the reference XLSX"))?;
    let mut workers = BTreeMap::new();
    let mut summary = workbook_summary::Summaries::default();
    let mut formulas = Vec::new();
    let mut consolidated = Vec::new();
    for (index, name) in xlsx.sheet_names().to_owned().iter().enumerate() {
        let number = index + 1;
        let label = header(&Data::String(name.clone()));
        if matches!(label.as_str(), "leia me" | "leia-me" | "rubricas") {
            continue;
        }
        let data = xlsx
            .worksheet_range(name)
            .map_err(|_| anyhow::anyhow!("Cannot read sheet {number}"))?;
        let offset = data.start().map_or(0, |(row, _)| row as usize);
        let rows = data.rows().collect::<Vec<_>>();
        if let Some(kind) = workbook_summary::kind(&label) {
            let formulas = if generated {
                Some(xlsx.worksheet_formula(name).map_err(|_| {
                    anyhow::anyhow!("Cannot read consolidated formulas on sheet {number}")
                })?)
            } else {
                None
            };
            consolidated.push((kind, number, offset, data, formulas));
            continue;
        }
        let (cpf,mut sheet)=worker_sheet(&rows,offset,number,ids.get(&number).copied())?
            .with_context(||format!("Unrecognized worker worksheet {number}; required detail headers or rows are missing"))?;
        if generated {
            let cached_formulas = xlsx
                .worksheet_formula(name)
                .map_err(|_| anyhow::anyhow!("Cannot read formulas on sheet {number}"))?;
            for &cell in &sheet.considered_cells {
                if cached_formulas.get_value(cell).is_none_or(String::is_empty) {
                    formulas.push(format!(
                        "Generated worker sheet {number}, row {} · formula missing in column {}",
                        cell.0 + 1,
                        cell.1 + 1
                    ));
                }
            }
        }
        sheet.name = name.clone();
        ensure!(
            workers.insert(cpf, sheet).is_none(),
            "Worker appears more than once at sheet {number}"
        );
    }
    for (kind, number, offset, data, formulas) in consolidated {
        workbook_summary::read(
            kind,
            number,
            offset,
            &data,
            formulas.as_ref(),
            &workers,
            &mut summary,
        )?;
    }
    ensure!(
        !workers.is_empty(),
        "No worker detail sheets with recognized headers were found"
    );
    Ok(Workbook {
        workers,
        summary,
        formulas,
    })
}

#[derive(Default)]
struct Comparison {
    differences: Vec<String>,
    representation: Vec<String>,
    rows: usize,
}

impl Comparison {
    fn metric(&mut self, where_: &str, field: &str, expected: Decimal, actual: Option<Decimal>) {
        // Cached formula results use Excel's binary number representation.
        if actual.map(|value| value.round_dp(8)) != Some(expected.round_dp(8)) {
            let actual_text = actual.map_or_else(|| "absent".into(), |value| value.to_string());
            let delta = actual
                .and_then(|value| value.checked_sub(expected))
                .map_or_else(|| "—".into(), |value| value.to_string());
            self.differences.push(format!("{where_} · {field} · expected {expected}, actual {actual_text}, difference {delta}"));
        }
    }

    fn total(&mut self, where_: &str, expected: [Decimal; 2], actual: Option<&Figures>) {
        self.metric(
            where_,
            "considered value",
            expected[0],
            actual.map(|item| item.value),
        );
        self.metric(
            where_,
            "considered hours",
            expected[1],
            actual.map(|item| item.hours),
        );
    }

    fn percentage(
        &mut self,
        where_: &str,
        base: Decimal,
        rate: Decimal,
        calculated: Option<&Percentage>,
    ) {
        self.metric(where_, "percentage base", base, calculated.map(|p| p.base));
        let additional = base * rate;
        self.metric(
            where_,
            "additional percentage",
            additional,
            calculated.map(|p| p.additional),
        );
        self.metric(
            where_,
            "amount including percentage",
            base + additional,
            calculated.map(|p| p.final_amount),
        );
    }
}

fn compare(
    expected: &BTreeMap<String, WorkerSheet>,
    actual: &CompleteReport,
    rate: Decimal,
) -> Comparison {
    let mut check = Comparison::default();
    let report = &actual.summary;
    let workers: BTreeMap<_, _> = report
        .workers
        .iter()
        .map(|worker| (&worker.key.cpf, worker))
        .collect();
    let mut company = [Decimal::ZERO; 2];
    let mut company_months = BTreeMap::<_, [Decimal; 2]>::new();
    let codes: Vec<_> = report
        .columns
        .iter()
        .map(|column| &column.key.code)
        .collect();
    for (cpf, sheet) in expected {
        let location = format!("worker sheet {}", sheet.number);
        let Some(worker) = workers.get(cpf) else {
            check
                .differences
                .push(format!("{location} missing from consultation"));
            continue;
        };
        let mut lines = BTreeMap::<_, Cells>::new();
        for line in actual
            .worker_lines
            .get(&worker.key)
            .into_iter()
            .flatten()
            .filter(|line| line.scope != RubricScope::OutsideScope)
        {
            lines
                .entry((line.period.as_str(), line.rubric.code.as_str()))
                .or_default()
                .accumulate(Cells::detail(line));
        }
        for period in &report.periods {
            for code in &codes {
                if !sheet.rows.contains_key(&(period.clone(), (*code).clone())) {
                    check.differences.push(format!(
                        "{location} · {period} · {code} missing from workbook"
                    ));
                }
            }
        }
        let mut subtotals = BTreeMap::<_, [Decimal; 2]>::new();
        for ((period, code), (row, expected)) in &sheet.rows {
            check.rows += 1;
            let location = format!("{location}, row {row} · {period} · {code}");
            if !codes.iter().any(|configured| *configured == code) {
                check
                    .differences
                    .push(format!("{location} outside reference profile"));
                continue;
            }
            let actual = lines.get(&(period.as_str(), code.as_str()));
            let actual_quantity = actual.and_then(|line| line.original_quantity);
            if expected.original_quantity.is_some() || actual_quantity.is_some() {
                // The workbook fills absent rubric quantities with zero on its comparison grid.
                check.metric(
                    &location,
                    "original quantity",
                    expected.original_quantity.unwrap_or_default(),
                    Some(actual_quantity.unwrap_or_default()),
                );
            }
            check.metric(
                &location,
                "original value",
                expected.original_value,
                Some(actual.map_or(Decimal::ZERO, |line| line.original_value)),
            );
            check.metric(
                &location,
                "considered value",
                expected.value,
                Some(actual.map_or(Decimal::ZERO, |line| line.value)),
            );
            check.metric(
                &location,
                "considered hours",
                expected.hours,
                Some(actual.map_or(Decimal::ZERO, |line| line.hours)),
            );
            let subtotal = subtotals.entry(period.as_str()).or_default();
            subtotal[0] += expected.value;
            subtotal[1] += expected.hours;
        }
        let mut accumulated = [Decimal::ZERO; 2];
        for month in &worker.months {
            let expected = subtotals
                .get(month.period.as_str())
                .copied()
                .unwrap_or_default();
            let aggregate = company_months.entry(month.period.as_str()).or_default();
            aggregate[0] += expected[0];
            aggregate[1] += expected[1];
            accumulated[0] += expected[0];
            accumulated[1] += expected[1];
            let zero = Figures::default();
            check.total(
                &format!("{location} · {} subtotal", month.period),
                expected,
                month.figures.as_ref().or(Some(&zero)),
            );
            if let Some((row, cached)) = sheet.subtotals.get(&month.period) {
                check.total(
                    &format!("{location}, row {row} · {} cached subtotal", month.period),
                    *cached,
                    month.figures.as_ref().or(Some(&zero)),
                );
            }
        }
        check.total(
            &format!("{location} · accumulated total"),
            accumulated,
            worker.totals.as_ref(),
        );
        check.percentage(&location, accumulated[0], rate, worker.percentage.as_ref());
        if let Some((row, cached)) = sheet.accumulated {
            check.total(
                &format!("{location}, row {row} · cached total"),
                cached,
                worker.totals.as_ref(),
            );
        }
        company[0] += accumulated[0];
        company[1] += accumulated[1];
    }
    for (index, worker) in report.workers.iter().enumerate() {
        if !expected.contains_key(&worker.key.cpf) {
            check.differences.push(format!(
                "consultation worker #{} missing from workbook",
                index + 1
            ));
        }
    }
    for month in &report.monthly_totals {
        let expected = company_months
            .get(month.period.as_str())
            .copied()
            .unwrap_or_default();
        let zero = Figures::default();
        check.total(
            &format!("company subtotal · {}", month.period),
            expected,
            month.figures.as_ref().or(Some(&zero)),
        );
    }
    check.total("company total", company, report.totals.as_ref());
    check.percentage(
        "company total",
        company[0],
        rate,
        report.percentage.as_ref(),
    );
    check
}

#[tokio::test]
#[ignore = "Requires the private reference XLSX and read-only access to its published company"]
async fn compare_private_reference_workbook() -> Result<()> {
    let path = std::env::var_os("ESOCIAL_REFERENCE_XLSX").context("Set ESOCIAL_REFERENCE_XLSX")?;
    let mapping = std::env::var_os("ESOCIAL_REFERENCE_SHEET_MAP");
    let expected = workbook(Path::new(&path), mapping.as_deref().map(Path::new), false)?;
    if let Some(exported) = std::env::var_os("ESOCIAL_EXPORTED_XLSX") {
        let exported = workbook(Path::new(&exported), None, true)?;
        return print_comparison(&expected, compare_workbooks(&expected, &exported));
    }
    let selected_profile =
        std::env::var("ESOCIAL_REFERENCE_MODE").unwrap_or_else(|_| "reference".into());
    ensure!(
        matches!(selected_profile.as_str(), "reference" | "company"),
        "Use reference or company for ESOCIAL_REFERENCE_MODE"
    );
    let bounds = expected
        .workers
        .values()
        .flat_map(|worker| worker.rows.keys().map(|(period, _)| period))
        .collect::<std::collections::BTreeSet<_>>();
    let rate = std::env::var("ESOCIAL_REFERENCE_RATE")
        .ok()
        .map(|rate| Decimal::from_str_exact(&rate))
        .transpose()?
        .unwrap_or(Decimal::new(45, 3));
    let mut query = Query {
        company_id: std::env::var("ESOCIAL_REFERENCE_COMPANY_ID")
            .context("Set ESOCIAL_REFERENCE_COMPANY_ID")?
            .parse()?,
        first: bounds.first().unwrap().to_string(),
        last: bounds.last().unwrap().to_string(),
        reference_profile: selected_profile == "reference",
        catalog_id: std::env::var("ESOCIAL_REFERENCE_CATALOG_ID")
            .ok()
            .map(|id| id.parse())
            .transpose()?,
        profile_id: std::env::var("ESOCIAL_REFERENCE_PROFILE_ID")
            .ok()
            .map(|id| id.parse())
            .transpose()?,
        rate: Some(rate),
        ..Query::default()
    };
    let periods =
        validate(&mut query).map_err(|_| anyhow::anyhow!("Invalid reference period or rate"))?;
    let (dataset, _) = repository::snapshot(&crate::db::connect().await?, &query, &periods)
        .await
        .map_err(|_| anyhow::anyhow!("Cannot read the reference company consultation"))?;
    let actual = calculate_all(&query, periods, dataset)?;
    let mut check = compare(&expected.workers, &actual, rate);
    let exported = crate::consultation_export::xlsx(
        &query,
        &actual,
        crate::consultation_export::Metadata {
            timestamp: chrono::Utc::now().to_rfc3339(),
            employer_kind: None,
            employer_number: None,
            cnpj: None,
            establishments: Vec::new(),
        },
    )?;
    let mut file = tempfile::NamedTempFile::new()?;
    use std::io::Write;
    file.write_all(&exported)?;
    let exported = workbook(file.path(), None, true)?;
    workbook_summary::compare(&expected.summary, &exported.summary, &mut check);
    check.differences.extend(exported.formulas);
    print_comparison(&expected, check)
}

fn print_comparison(expected: &Workbook, check: Comparison) -> Result<()> {
    for difference in &check.differences {
        eprintln!("Numerical or formula: {difference}");
    }
    for difference in &check.representation {
        eprintln!("Coverage or layout: {difference}");
    }
    println!("Compared {} workers and {} detail rows. {} numerical or formula differences. {} coverage or layout notes.",
        expected.workers.len(),check.rows,check.differences.len(),check.representation.len());
    ensure!(
        check.differences.is_empty(),
        "Reference workbook differences detected"
    );
    Ok(())
}

fn compare_workbooks(expected: &Workbook, actual: &Workbook) -> Comparison {
    let mut result = Comparison::default();
    for (cpf, sheet) in &expected.workers {
        let Some(other) = actual.workers.get(cpf) else {
            result.differences.push(format!(
                "Expected worker sheet {} missing from export",
                sheet.number
            ));
            continue;
        };
        for ((period, code), (row, expected)) in &sheet.rows {
            result.rows += 1;
            let location = format!(
                "Original sheet {}, row {row} · {period} · {code}",
                sheet.number
            );
            let key = (period.clone(), code.clone());
            let Some((actual_row, actual)) = other.rows.get(&key) else {
                result.differences.push(format!(
                    "{location} is missing in exported sheet {}",
                    other.number
                ));
                continue;
            };
            let location = format!(
                "{location} · exported sheet {}, row {actual_row}",
                other.number
            );
            result.metric(
                &location,
                "original quantity",
                expected.original_quantity.unwrap_or_default(),
                Some(actual.original_quantity.unwrap_or_default()),
            );
            result.metric(
                &location,
                "original value",
                expected.original_value,
                Some(actual.original_value),
            );
            result.metric(
                &location,
                "considered value",
                expected.value,
                Some(actual.value),
            );
            result.metric(
                &location,
                "considered hours",
                expected.hours,
                Some(actual.hours),
            );
            if expected.original_quantity.is_none() != actual.original_quantity.is_none()
                || sheet.coverage.get(&key) != other.coverage.get(&key)
            {
                result.representation.push(format!(
                    "{location} · source coverage or blank quantity representation differs"
                ));
            }
        }
        for ((period, code), (row, _)) in &other.rows {
            if !sheet.rows.contains_key(&(period.clone(), code.clone())) {
                result.differences.push(format!(
                    "Exported sheet {}, row {row} · unexpected {period} · {code}",
                    other.number
                ));
            }
        }
        for (period, (row, figures)) in &sheet.subtotals {
            let other_figures = other.subtotals.get(period).map(|(_, figures)| figures);
            result.metric(
                &format!("Original sheet {}, row {row} · {period}", sheet.number),
                "subtotal value",
                figures[0],
                other_figures.map(|f| f[0]),
            );
            result.metric(
                &format!("Original sheet {}, row {row} · {period}", sheet.number),
                "subtotal hours",
                figures[1],
                other_figures.map(|f| f[1]),
            );
        }
        if let Some((row, figures)) = sheet.accumulated {
            let other_figures = other.accumulated.map(|(_, figures)| figures);
            result.metric(
                &format!("Original sheet {}, row {row}", sheet.number),
                "accumulated value",
                figures[0],
                other_figures.map(|f| f[0]),
            );
            result.metric(
                &format!("Original sheet {}, row {row}", sheet.number),
                "accumulated hours",
                figures[1],
                other_figures.map(|f| f[1]),
            );
        }
    }
    for (cpf, sheet) in &actual.workers {
        if !expected.workers.contains_key(cpf) {
            result
                .differences
                .push(format!("Unexpected exported worker sheet {}", sheet.number));
        }
    }
    workbook_summary::compare(&expected.summary, &actual.summary, &mut result);
    result.differences.extend(actual.formulas.iter().cloned());
    result
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/support/worker_registry.rs"]
mod synthetic_xlsx;

#[test]
fn reads_fictional_xlsx_and_reports_individual_field_differences() -> Result<()> {
    use module_esocial::payroll::REFERENCE_PROFILE;
    use std::io::Write;

    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    let mut append = |row, cells: &[&str]| {
        sheet.push_str(&format!(r#"<row r="{row}">"#));
        for (column, text) in ('A'..='Z').zip(cells) {
            sheet.push_str(&format!(
                r#"<c r="{column}{row}" t="inlineStr"><is><t>{text}</t></is></c>"#
            ));
        }
        sheet.push_str("</row>");
    };
    let cpf = "01234567890";
    append(1, &["CPF", cpf]);
    append(
        2,
        &[
            "Competência",
            "Cód.  rubrica",
            "Horas",
            "Valor (R$)",
            "Horas consideradas",
            "Valor considerado (R$)",
        ],
    );
    for (index, rule) in REFERENCE_PROFILE.iter().enumerate() {
        let values = if rule.code == "42" {
            ["2", "2,60", "2", "2,50"]
        } else {
            ["", "0", "0", "0"]
        };
        append(
            index + 3,
            &[
                "2026-01", rule.code, values[0], values[1], values[2], values[3],
            ],
        );
    }
    sheet.push_str("</sheetData></worksheet>");
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(&synthetic_xlsx::workbook(&sheet))?;
    let expected = workbook(file.path(), None, false)?;
    let input = Dataset {
        company: CompanyOption {
            id: 1,
            name: "Fictícia".into(),
        },
        company_periods: vec!["2026-01".into()],
        catalogs: Vec::new(),
        registrations: Vec::new(),
        rules: Vec::new(),
        pending: Vec::new(),
        remuneration: vec![Remuneration {
            cpf: cpf.into(),
            name: None,
            relationship: None,
            source_group: None,
            matricula: None,
            period: "2026-01".into(),
            code: "42".into(),
            table: "TEST".into(),
            quantity: Some(Decimal::TWO),
            amount: Decimal::new(250, 2),
            missing_quantity: false,
            natures: Default::default(),
            nature_missing: true,
        }],
    };
    let query = Query {
        first: "2026-01".into(),
        last: "2026-01".into(),
        reference_profile: true,
        ..Query::default()
    };
    let actual = calculate_all(&query, vec!["2026-01".into()], input)?;
    let check = compare(&expected.workers, &actual, Decimal::new(45, 3));
    assert_eq!(check.rows, REFERENCE_PROFILE.len());
    assert_eq!(
        check.differences,
        ["worker sheet 1, row 3 · 2026-01 · 42 · original value · expected 2.60, actual 2.50, difference -0.10"]
    );
    Ok(())
}

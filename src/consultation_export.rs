//! Serialize an already calculated consultation. No database or HTTP dependencies.
use anyhow::Result;
use module_esocial::{consultation::*, model::Decimal};
use rust_xlsxwriter::{utility::row_col_to_cell, Format, Formula, Workbook, Worksheet};
use std::collections::{BTreeMap, BTreeSet};

mod plan;
use plan::{Grid, Row, Rule, Totals};

const WORKER_HEADER: u32 = 4;
const TOTALS: &str = "Totais";
const RULES: &str = "Rubricas";
const README: &str = "Leia-me";
const BY_RUBRIC: &str = "Totais por rubrica";
const PERCENTAGE: &str = "Percentual";

#[derive(Debug)]
pub(crate) struct ExportLimit;

impl std::fmt::Display for ExportLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("payroll workbook exceeds the export size limit")
    }
}

impl std::error::Error for ExportLimit {}

pub(crate) struct Metadata {
    pub timestamp: String,
    pub employer_kind: Option<String>,
    pub employer_number: Option<String>,
    pub cnpj: Option<String>,
    pub establishments: Vec<String>,
}

struct Styles {
    header: Format,
    money: Format,
    hours: Format,
    original_hours: Format,
    percent: Format,
}

impl Styles {
    fn new() -> Self {
        Self {
            header: Format::new()
                .set_bold()
                .set_background_color(0xE1ECF8)
                .set_text_wrap(),
            money: Format::new().set_num_format("\"R$\" #,##0.00"),
            hours: Format::new().set_num_format("#,##0.00"),
            original_hours: Format::new().set_num_format("#,##0.00##"),
            percent: Format::new().set_num_format("0.00%"),
        }
    }
}

pub(crate) fn xlsx(
    query: &Query,
    complete: &CompleteReport,
    metadata: Metadata,
) -> Result<Vec<u8>> {
    let grids = plan::build(complete)?;
    let styles = Styles::new();
    let mut workbook = Workbook::new();
    let rate_ref = readme(workbook.add_worksheet(), query, complete, metadata, &styles)?;
    let switches = rubrics(workbook.add_worksheet(), complete, &grids, &styles)?;
    let mut used = [README, RULES, TOTALS, BY_RUBRIC, PERCENTAGE, "History"]
        .map(str::to_lowercase)
        .into_iter()
        .collect();
    let references = grids
        .iter()
        .map(|grid| {
            let name = sheet_name(
                grid.worker.name.as_deref().unwrap_or("Trabalhador"),
                &mut used,
            );
            worker_sheet(workbook.add_worksheet(), &name, grid, &switches, &styles)
        })
        .collect::<Result<Vec<_>>>()?;
    let total_refs = totals_sheet(workbook.add_worksheet(), complete, &references, &styles)?;
    rubric_totals(
        workbook.add_worksheet(),
        &switches,
        &grids,
        &references,
        &styles,
    )?;
    percentage_sheet(
        workbook.add_worksheet(),
        complete,
        &total_refs,
        &rate_ref,
        &styles,
    )?;
    let bytes = workbook.save_to_buffer()?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(ExportLimit.into());
    }
    Ok(bytes)
}

fn sheet_name(value: &str, used: &mut BTreeSet<String>) -> String {
    let clean = value
        .chars()
        .map(|c| {
            if c.is_control() || "[]:*?/\\'".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>();
    let clean = clean.trim();
    let clean = if clean.is_empty() {
        "Trabalhador"
    } else {
        clean
    };
    for index in 1.. {
        let suffix = if index == 1 {
            String::new()
        } else {
            format!(" ({index})")
        };
        let mut width = suffix.encode_utf16().count();
        let stem: String = clean
            .chars()
            .take_while(|c| {
                width += c.len_utf16();
                width <= 31
            })
            .collect();
        let candidate = format!("{}{suffix}", stem.trim_end());
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!()
}

fn link(sheet: &str, row: u32, col: u16) -> String {
    format!(
        "'{}'!{}",
        sheet.replace('\'', "''"),
        row_col_to_cell(row, col)
    )
}

fn sum_refs(cells: impl IntoIterator<Item = String>) -> String {
    let cells = cells.into_iter().collect::<Vec<_>>();
    if cells.is_empty() {
        return "=0".into();
    }
    format!(
        "={}",
        cells
            .chunks(200)
            .map(|group| format!("SUM({})", group.join(",")))
            .collect::<Vec<_>>()
            .join("+")
    )
}

fn sum_column(col: u16, first: u32, end: u32) -> String {
    if first == end {
        return "=0".into();
    }
    format!(
        "=SUM({}:{})",
        row_col_to_cell(first, col),
        row_col_to_cell(end - 1, col)
    )
}

fn formula(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    text: String,
    value: Decimal,
    style: Option<&Format>,
) -> Result<()> {
    let formula = Formula::new(text).set_result(value.normalize().to_string());
    if let Some(style) = style {
        sheet.write_formula_with_format(row, col, formula, style)?;
    } else {
        sheet.write_formula(row, col, formula)?;
    }
    Ok(())
}

fn number(sheet: &mut Worksheet, row: u32, col: u16, value: Decimal, style: &Format) -> Result<()> {
    // Excel cells are IEEE 754 numbers. Source data and fold verification stay decimal.
    sheet.write_number_with_format(row, col, value.to_string().parse::<f64>()?, style)?;
    Ok(())
}

fn header(sheet: &mut Worksheet, row: u32, cells: &[&str], styles: &Styles) -> Result<()> {
    for (col, cell) in cells.iter().enumerate() {
        sheet.write_string_with_format(row, col as u16, *cell, &styles.header)?;
    }
    sheet.set_row_height(row, 29)?;
    sheet.set_freeze_panes(row + 1, 0)?;
    Ok(())
}

fn readme(
    sheet: &mut Worksheet,
    query: &Query,
    complete: &CompleteReport,
    metadata: Metadata,
    styles: &Styles,
) -> Result<String> {
    sheet
        .set_name(README)?
        .set_column_width(0, 37)?
        .set_column_width(1, 105)?;
    header(
        sheet,
        0,
        &["Consulta de horas extras", "Informação da exportação"],
        styles,
    )?;
    let report = &complete.summary;
    let missing = report
        .periods
        .iter()
        .filter(|period| !report.company_periods.contains(period))
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let filters = [
        ("Empresa",report.company.name.clone()),
        ("Identificador da empresa",report.company.id.to_string()),
        ("Tipo de inscrição do empregador",metadata.employer_kind.unwrap_or_default()),
        ("Inscrição do empregador",metadata.employer_number.unwrap_or_default()),
        ("CNPJ cadastrado",metadata.cnpj.unwrap_or_default()),
        ("Competência inicial",query.first.clone()),
        ("Competência final",query.last.clone()),
        ("Competências selecionadas",report.periods.join(", ")),
        ("Competências com remuneração efetiva",report.company_periods.join(", ")),
        ("Competências sem remuneração efetiva",missing),
        ("Método do divisor",report.average_method.label().into()),
        ("Situação atual do vínculo",query.status.map(|status|status.label()).unwrap_or("Todas").into()),
        ("Agrupamento",if query.group==GroupBy::Person {"Por CPF"} else {"Por vínculo"}.into()),
        ("Cobertura",match query.coverage {
            CoverageFilter::WithRemuneration=>"Com remuneração ou evento pendente",
            CoverageFilter::All=>"Inclui cadastrados sem remuneração",
            CoverageFilter::WithoutRemuneration=>"Somente sem remuneração efetiva",
        }.into()),
        ("Catálogo selecionado",query.catalog_id.map_or_else(||"Associado à empresa".into(),|id|id.to_string())),
        ("Perfil selecionado",if query.reference_profile {"Perfil da planilha de referência".into()} else {
            query.profile_id.map_or_else(||"Associado à empresa".into(),|id|id.to_string())
        }),
        ("Gerado em (UTC)",metadata.timestamp),
        ("Versão da aplicação",option_env!("PLATFORM_BUILD_ID").unwrap_or(env!("CARGO_PKG_VERSION")).into()),
        ("Consulta aplicada (JSON)",serde_json::to_string(query)?),
        ("Origem dos totais","Remuneração publicada na data da geração. A consulta pode ter sido atualizada desde a abertura da tela.".into()),
        ("Cobertura da grade","A coluna Cobertura distingue rubrica ausente de competência sem evento. Quantidades originais ausentes permanecem em branco.".into()),
        ("Recalcular","Altere os valores 1/0 na aba Rubricas. O percentual incide sobre o valor considerado acumulado.".into()),
        ("Médias",if report.average.as_ref().is_some_and(|average|average.provisional) {"Parciais".into()} else {"Sem ressalva de cobertura".into()}),
        ("Remuneração esperada ausente",report.coverage.expected_missing.to_string()),
        ("Cobertura desconhecida",report.coverage.unknown.to_string()),
        ("Quantidades incompletas",if report.coverage.missing_quantities {"Sim"} else {"Não"}.into()),
        ("Eventos pendentes ou conflitantes",if report.pending_company {"Sim"} else {"Não"}.into()),
    ];
    let mut row = 1;
    for (name, value) in filters {
        if value.chars().count() > 32767 {
            return Err(ExportLimit.into());
        }
        sheet
            .write_string(row, 0, name)?
            .write_string(row, 1, value)?;
        row += 1;
    }
    if metadata.establishments.len() > 1000 {
        return Err(ExportLimit.into());
    }
    for id in metadata.establishments {
        sheet
            .write_string(row, 0, "CNPJ de estabelecimento")?
            .write_string(row, 1, id)?;
        row += 1;
    }
    sheet
        .write_string(row, 0, "Divisor mensal")?
        .write_number(row, 1, report.monthly_divisor)?;
    row += 1;
    sheet.write_string(row, 0, "Percentual adicional")?;
    let rate_ref = link(README, row, 1);
    if let Some(rate) = complete.rate {
        number(sheet, row, 1, rate, &styles.percent)?;
    }
    row += 1;
    sheet
        .write_string(row, 0, "Trabalhadores com remuneração")?
        .write_number(row, 1, report.workers_with_remuneration as u32)?;
    row += 1;
    sheet
        .write_string(row, 0, "Trabalhadores com valor considerado")?
        .write_number(row, 1, report.workers_with_value as u32)?;
    row += 1;
    for entry in &report.catalogs {
        sheet
            .write_string(row, 0, "Catálogo e perfil vigentes")?
            .write_string(
                row,
                1,
                format!(
                    "{} · {} · {} · {} a {}",
                    entry.catalog,
                    entry.source,
                    entry.profile.as_deref().unwrap_or("Sem perfil"),
                    entry.first,
                    entry.last
                ),
            )?;
        row += 1;
    }
    let applied = |flag| match flag {
        Some(true) => "Sim",
        Some(false) => "Não",
        None => "Conforme perfil",
    };
    for rule in &query.overrides {
        sheet
            .write_string(row, 0, "Ajuste temporário")?
            .write_string(
                row,
                1,
                format!(
                    "{} / {} · incluir valor {} · contar horas {}",
                    rule.rubric.code,
                    rule.rubric.table.as_deref().unwrap_or("todas as tabelas"),
                    applied(rule.include_value),
                    applied(rule.count_hours)
                ),
            )?;
        row += 1;
    }
    for issue in &report.classification_issues {
        sheet
            .write_string(row, 0, "Rubrica a revisar")?
            .write_string(
                row,
                1,
                format!(
                    "{} / {} · {} · {}",
                    issue.key.code,
                    issue.key.table.as_deref().unwrap_or("todas as tabelas"),
                    issue.reason.label(),
                    issue.periods.join(", ")
                ),
            )?;
        row += 1;
    }
    Ok(rate_ref)
}

fn rubrics(
    sheet: &mut Worksheet,
    complete: &CompleteReport,
    grids: &[Grid<'_>],
    styles: &Styles,
) -> Result<BTreeMap<Rule, u32>> {
    sheet
        .set_name(RULES)?
        .set_column_width(0, 16)?
        .set_column_width(1, 20)?
        .set_column_width(2, 46)?
        .set_column_width(3, 16)?
        .set_column_width(4, 16)?
        .set_column_width(5, 48)?;
    header(
        sheet,
        0,
        &[
            "Cód. rubrica",
            "Tabela",
            "Descrição",
            "Incluir (1/0)",
            "Conta horas (1/0)",
            "Competências",
        ],
        styles,
    )?;
    let mut order = Vec::new();
    // Track all selected versions, including definitions unused by any worker.
    let mut periods = BTreeMap::<Rule, BTreeSet<String>>::new();
    let mut record = |rule: Rule, month: &str| {
        if !periods.contains_key(&rule) {
            order.push(rule.clone());
        }
        periods.entry(rule).or_default().insert(month.into());
    };
    for (period, rubrics) in &complete.configured_rubrics {
        for rubric in rubrics {
            record(Rule::from(rubric), period);
        }
    }
    for grid in grids {
        for (month, rows) in grid.months.iter().enumerate() {
            for detail in rows {
                record(detail.rule.clone(), &grid.worker.months[month].period);
            }
        }
    }
    let mut switches = BTreeMap::new();
    for (index, rule) in order.into_iter().enumerate() {
        let row = index as u32 + 1;
        sheet
            .write_string(row, 0, &rule.key.code)?
            .write_string(row, 1, rule.key.table.as_deref().unwrap_or(""))?
            .write_string(row, 2, &rule.description)?
            .write_number(row, 3, u32::from(rule.money))?
            .write_number(row, 4, u32::from(rule.hours))?
            .write_string(
                row,
                5,
                periods[&rule]
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
            )?;
        switches.insert(rule, row);
    }
    Ok(switches)
}

struct WorkerRefs {
    sheet: String,
    months: Vec<u32>,
    accumulated: u32,
    rubrics: BTreeMap<RubricKey, Vec<u32>>,
}

fn month_label(month: &Month) -> &'static str {
    if month.pending {
        return "Evento pendente";
    }
    match month.coverage {
        MonthCoverage::Effective => "Com remuneração efetiva",
        MonthCoverage::BeforeAdmission => "Antes da admissão",
        MonthCoverage::AfterTermination => "Após o desligamento",
        MonthCoverage::BetweenRelationships => "Entre vínculos",
        MonthCoverage::ExpectedMissing => "Remuneração esperada ausente",
        MonthCoverage::Unknown => "Cobertura desconhecida",
    }
}

fn worker_sheet(
    sheet: &mut Worksheet,
    name: &str,
    grid: &Grid<'_>,
    switches: &BTreeMap<Rule, u32>,
    styles: &Styles,
) -> Result<WorkerRefs> {
    sheet
        .set_name(name)?
        .set_column_width(0, 16)?
        .set_column_width(1, 14)?
        .set_column_width(2, 42)?
        .set_column_range_width(3, 8, 17)?
        .set_column_width(9, 17)?
        .set_column_width(10, 38)?;
    sheet
        .write_string(0, 0, "Trabalhador")?
        .write_string(
            0,
            1,
            grid.worker.name.as_deref().unwrap_or("Nome não cadastrado"),
        )?
        .write_string(1, 0, "CPF")?
        .write_string(1, 1, &grid.worker.key.cpf)?
        .write_string(2, 0, "Matrícula")?
        .write_string(2, 1, grid.worker.matriculas.join(", "))?;
    header(
        sheet,
        WORKER_HEADER,
        &[
            "Competência",
            "Cód. rubrica",
            "Descrição",
            "Horas",
            "Valor (R$)",
            "Incluir (1/0)",
            "Conta horas (1/0)",
            "Valor considerado (R$)",
            "Horas consideradas",
            "Tabela",
            "Cobertura",
        ],
        styles,
    )?;
    let mut next = WORKER_HEADER + 1;
    let mut months = Vec::new();
    let mut rubrics = BTreeMap::<_, Vec<_>>::new();
    for (month, rows) in grid.worker.months.iter().zip(&grid.months) {
        let first = next;
        for Row {
            rule,
            quantity,
            raw,
            considered,
            present,
            missing_quantity,
        } in rows
        {
            let row = next;
            next += 1;
            let switch = switches[rule];
            sheet
                .write_string(row, 0, &month.period)?
                .write_string(row, 1, &rule.key.code)?
                .write_string(row, 2, &rule.description)?
                .write_string(row, 9, rule.key.table.as_deref().unwrap_or(""))?;
            let coverage = if month.figures.is_none() {
                month_label(month)
            } else if !present {
                "Rubrica ausente no evento"
            } else if *missing_quantity {
                "Quantidade original ausente ou parcial"
            } else {
                "Consta no evento"
            };
            sheet.write_string(row, 10, coverage)?;
            if let Some(quantity) = quantity.or_else(|| (!present).then_some(Decimal::ZERO)) {
                number(sheet, row, 3, quantity, &styles.original_hours)?;
            }
            number(sheet, row, 4, *raw, &styles.money)?;
            formula(
                sheet,
                row,
                5,
                format!("={}", link(RULES, switch, 3)),
                Decimal::from(u32::from(rule.money)),
                None,
            )?;
            formula(
                sheet,
                row,
                6,
                format!("={}", link(RULES, switch, 4)),
                Decimal::from(u32::from(rule.hours)),
                None,
            )?;
            formula(
                sheet,
                row,
                7,
                format!("=E{}*F{}", row + 1, row + 1),
                considered.value,
                Some(&styles.money),
            )?;
            formula(
                sheet,
                row,
                8,
                format!("=D{}*G{}", row + 1, row + 1),
                considered.hours,
                Some(&styles.hours),
            )?;
            rubrics.entry(rule.key.clone()).or_default().push(row);
        }
        let subtotal = Totals::from(month.figures.as_ref());
        sheet
            .write_string_with_format(next, 0, &month.period, &styles.header)?
            .write_string_with_format(next, 2, "Subtotal", &styles.header)?
            .write_string(next, 10, month_label(month))?;
        formula(
            sheet,
            next,
            7,
            sum_column(7, first, next),
            subtotal.value,
            Some(&styles.money),
        )?;
        formula(
            sheet,
            next,
            8,
            sum_column(8, first, next),
            subtotal.hours,
            Some(&styles.hours),
        )?;
        months.push(next);
        next += 1;
    }
    sheet.write_string_with_format(next, 2, "Total do período", &styles.header)?;
    let sum = Totals::from(grid.worker.totals.as_ref());
    formula(
        sheet,
        next,
        7,
        sum_refs(months.iter().map(|&row| row_col_to_cell(row, 7))),
        sum.value,
        Some(&styles.money),
    )?;
    formula(
        sheet,
        next,
        8,
        sum_refs(months.iter().map(|&row| row_col_to_cell(row, 8))),
        sum.hours,
        Some(&styles.hours),
    )?;
    Ok(WorkerRefs {
        sheet: name.into(),
        months,
        accumulated: next,
        rubrics,
    })
}

struct TotalRefs {
    value_col: u16,
    company_row: u32,
}

fn worker_text(sheet: &mut Worksheet, row: u32, worker: &Worker) -> Result<()> {
    sheet
        .write_string(
            row,
            0,
            worker.name.as_deref().unwrap_or("Nome não cadastrado"),
        )?
        .write_string(row, 1, &worker.key.cpf)?
        .write_string(row, 2, worker.matriculas.join(", "))?;
    Ok(())
}

fn totals_sheet(
    sheet: &mut Worksheet,
    complete: &CompleteReport,
    references: &[WorkerRefs],
    styles: &Styles,
) -> Result<TotalRefs> {
    let report = &complete.summary;
    let mut names = vec!["Trabalhador", "CPF", "Matrícula"];
    names.extend(report.periods.iter().map(String::as_str));
    names.extend([
        "Valor total (R$)",
        "Horas consideradas",
        "Divisor",
        "Média mensal (R$)",
        "Média mensal (h)",
        "Cobertura",
    ]);
    let value_col = 3 + report.periods.len() as u16;
    sheet
        .set_name(TOTALS)?
        .set_column_width(0, 36)?
        .set_column_width(1, 16)?
        .set_column_width(2, 19)?
        .set_column_range_width(3, value_col + 4, 16)?
        .set_column_width(value_col + 5, 32)?;
    header(sheet, 0, &names, styles)?;
    for (index, (worker, refs)) in report.workers.iter().zip(references).enumerate() {
        let row = index as u32 + 1;
        worker_text(sheet, row, worker)?;
        for (index, (month, &source)) in worker.months.iter().zip(&refs.months).enumerate() {
            if let Some(figures) = &month.figures {
                formula(
                    sheet,
                    row,
                    3 + index as u16,
                    format!("={}", link(&refs.sheet, source, 7)),
                    figures.value,
                    Some(&styles.money),
                )?;
            }
        }
        let sum = Totals::from(worker.totals.as_ref());
        formula(
            sheet,
            row,
            value_col,
            format!("={}", link(&refs.sheet, refs.accumulated, 7)),
            sum.value,
            Some(&styles.money),
        )?;
        formula(
            sheet,
            row,
            value_col + 1,
            format!("={}", link(&refs.sheet, refs.accumulated, 8)),
            sum.hours,
            Some(&styles.hours),
        )?;
        let label = if worker.totals.is_none() {
            "Sem remuneração efetiva"
        } else if worker
            .average
            .as_ref()
            .is_some_and(|average| average.provisional)
        {
            "Média parcial"
        } else {
            "Com remuneração efetiva"
        };
        averages(
            sheet,
            row,
            value_col,
            report.monthly_divisor,
            worker.average.as_ref(),
            styles,
        )?;
        sheet.write_string(row, value_col + 5, label)?;
    }
    let company_row = report.workers.len() as u32 + 1;
    sheet.write_string_with_format(company_row, 0, "Total da empresa", &styles.header)?;
    for (index, month) in report.monthly_totals.iter().enumerate() {
        if let Some(figures) = &month.figures {
            let col = 3 + index as u16;
            formula(
                sheet,
                company_row,
                col,
                sum_column(col, 1, company_row),
                figures.value,
                Some(&styles.money),
            )?;
        }
    }
    let sum = Totals::from(report.totals.as_ref());
    formula(
        sheet,
        company_row,
        value_col,
        sum_column(value_col, 1, company_row),
        sum.value,
        Some(&styles.money),
    )?;
    formula(
        sheet,
        company_row,
        value_col + 1,
        sum_column(value_col + 1, 1, company_row),
        sum.hours,
        Some(&styles.hours),
    )?;
    averages(
        sheet,
        company_row,
        value_col,
        report.monthly_divisor,
        report.average.as_ref(),
        styles,
    )?;
    Ok(TotalRefs {
        value_col,
        company_row,
    })
}

fn averages(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    divisor: u32,
    average: Option<&MonthlyAverage>,
    styles: &Styles,
) -> Result<()> {
    sheet.write_number(row, col + 2, divisor)?;
    if let Some(average) = average {
        let divisor = row_col_to_cell(row, col + 2);
        formula(
            sheet,
            row,
            col + 3,
            format!("={}/{divisor}", row_col_to_cell(row, col)),
            average.value,
            Some(&styles.money),
        )?;
        formula(
            sheet,
            row,
            col + 4,
            format!("={}/{divisor}", row_col_to_cell(row, col + 1)),
            average.hours,
            Some(&styles.hours),
        )?;
    }
    Ok(())
}

fn rubric_totals(
    sheet: &mut Worksheet,
    switches: &BTreeMap<Rule, u32>,
    grids: &[Grid<'_>],
    refs: &[WorkerRefs],
    styles: &Styles,
) -> Result<()> {
    sheet
        .set_name(BY_RUBRIC)?
        .set_column_width(0, 36)?
        .set_column_range_width(1, 6, 19)?;
    header(
        sheet,
        0,
        &[
            "Trabalhador",
            "CPF",
            "Matrícula",
            "Cód. rubrica",
            "Tabela",
            "Valor considerado (R$)",
            "Horas consideradas",
        ],
        styles,
    )?;
    let keys = switches
        .keys()
        .map(|rule| &rule.key)
        .collect::<BTreeSet<_>>();
    let mut row = 1;
    let mut subtotals = Vec::new();
    let mut grand = Totals::default();
    for key in keys {
        let first = row;
        let mut subtotal = Totals::default();
        for (grid, refs) in grids.iter().zip(refs) {
            let Some(rows) = refs.rubrics.get(key) else {
                continue;
            };
            let figures = grid.by_rubric.get(key).cloned().unwrap_or_default();
            subtotal.add(&figures)?;
            worker_text(sheet, row, grid.worker)?;
            sheet.write_string(row, 3, &key.code)?.write_string(
                row,
                4,
                key.table.as_deref().unwrap_or(""),
            )?;
            formula(
                sheet,
                row,
                5,
                sum_refs(rows.iter().map(|&row| link(&refs.sheet, row, 7))),
                figures.value,
                Some(&styles.money),
            )?;
            formula(
                sheet,
                row,
                6,
                sum_refs(rows.iter().map(|&row| link(&refs.sheet, row, 8))),
                figures.hours,
                Some(&styles.hours),
            )?;
            row += 1;
        }
        sheet
            .write_string_with_format(row, 0, "Subtotal da rubrica", &styles.header)?
            .write_string(row, 3, &key.code)?
            .write_string(row, 4, key.table.as_deref().unwrap_or(""))?;
        formula(
            sheet,
            row,
            5,
            sum_column(5, first, row),
            subtotal.value,
            Some(&styles.money),
        )?;
        formula(
            sheet,
            row,
            6,
            sum_column(6, first, row),
            subtotal.hours,
            Some(&styles.hours),
        )?;
        grand.add(&subtotal)?;
        subtotals.push(row);
        row += 1;
    }
    sheet.write_string_with_format(row, 0, "Total da empresa", &styles.header)?;
    formula(
        sheet,
        row,
        5,
        sum_refs(subtotals.iter().map(|&row| row_col_to_cell(row, 5))),
        grand.value,
        Some(&styles.money),
    )?;
    formula(
        sheet,
        row,
        6,
        sum_refs(subtotals.iter().map(|&row| row_col_to_cell(row, 6))),
        grand.hours,
        Some(&styles.hours),
    )?;
    Ok(())
}

fn percentage_sheet(
    sheet: &mut Worksheet,
    complete: &CompleteReport,
    total_refs: &TotalRefs,
    rate_ref: &str,
    styles: &Styles,
) -> Result<()> {
    sheet
        .set_name(PERCENTAGE)?
        .set_column_width(0, 36)?
        .set_column_range_width(1, 6, 20)?;
    header(
        sheet,
        0,
        &[
            "Trabalhador",
            "CPF",
            "Matrícula",
            "Base (R$)",
            "Percentual",
            "Adicional (R$)",
            "Total com adicional (R$)",
        ],
        styles,
    )?;
    let report = &complete.summary;
    for (index, worker) in report.workers.iter().enumerate() {
        let row = index as u32 + 1;
        worker_text(sheet, row, worker)?;
        write_percentage(
            sheet,
            row,
            worker.totals.as_ref(),
            worker.percentage.as_ref(),
            complete.rate,
            total_refs,
            rate_ref,
            styles,
        )?;
    }
    sheet.write_string_with_format(
        total_refs.company_row,
        0,
        "Total da empresa",
        &styles.header,
    )?;
    write_percentage(
        sheet,
        total_refs.company_row,
        report.totals.as_ref(),
        report.percentage.as_ref(),
        complete.rate,
        total_refs,
        rate_ref,
        styles,
    )
}

fn write_percentage(
    sheet: &mut Worksheet,
    row: u32,
    figures: Option<&Figures>,
    percentage: Option<&Percentage>,
    rate: Option<Decimal>,
    refs: &TotalRefs,
    rate_ref: &str,
    styles: &Styles,
) -> Result<()> {
    if let Some(figures) = figures {
        formula(
            sheet,
            row,
            3,
            format!("={}", link(TOTALS, row, refs.value_col)),
            figures.value,
            Some(&styles.money),
        )?;
    }
    if let (Some(percentage), Some(rate)) = (percentage, rate) {
        formula(
            sheet,
            row,
            4,
            format!("={rate_ref}"),
            rate,
            Some(&styles.percent),
        )?;
        formula(
            sheet,
            row,
            5,
            format!("=D{}*E{}", row + 1, row + 1),
            percentage.additional,
            Some(&styles.money),
        )?;
        formula(
            sheet,
            row,
            6,
            format!("=D{}+F{}", row + 1, row + 1),
            percentage.final_amount,
            Some(&styles.money),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

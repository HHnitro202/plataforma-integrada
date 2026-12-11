//! Fictional payroll with a generated export and a reference-shaped workbook.
//! Figures in the specification were added up by hand from the items below.
use super::{
    findings::Findings,
    formula::{Engine, Value},
    model::{Key, Model},
    package::{column_name, At, Book},
    spec::{self, Spec},
};
use anyhow::{Context, Result};
use module_esocial::{consultation::*, model::Decimal};
use rust_xlsxwriter::{Format, Formula, Workbook, Worksheet};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const FIRST: &str = "01234567890";
pub(super) const SECOND: &str = "00000000002";
const THIRD: &str = "00000000003";

const ITEMS: &[(&str, &str, &str, &str, &str, &str, &str)] = &[
    // cpf, competence, matrícula, code, table, quantity, amount
    (FIRST, "2026-01", "0001", "42", "A", "2", "20.10"),
    (FIRST, "2026-01", "0001", "42", "B", "1.5", "15.05"),
    (FIRST, "2026-01", "0001", "94", "A", "", "7.03"),
    (FIRST, "2026-01", "0001", "22", "A", "3", "9.30"),
    (FIRST, "2026-02", "0001", "42", "A", "4", "40.40"),
    (FIRST, "2026-02", "0001", "45", "B", "1", "18.36"),
    (FIRST, "2026-03", "0001", "42", "B", "2.25", "22.55"),
    (FIRST, "2026-03", "0001", "45", "A", "", "10.00"),
    (SECOND, "2026-01", "200", "45", "A", "0", "0"),
    (SECOND, "2026-01", "200", "42", "A", "1", "10.01"),
    (SECOND, "2026-03", "201", "42", "A", "3", "30.33"),
    (SECOND, "2026-03", "201", "94", "A", "", "8.36"),
    (THIRD, "2026-02", "", "1", "A", "220", "1500.00"),
    // Outside the specified period. Only used to build unacceptable reports.
    (FIRST, "2025-12", "0001", "42", "A", "5", "50.00"),
];

const SPEC: &str = r#"{
  "company_name": "Empresa fictícia",
  "employer": {"kind": "1", "number": "00A1B2C3"},
  "source_tables": ["A", "B"],
  "rubrics": [
    {"code": "42", "table": "A", "description": "HE 50%", "include_value": true, "count_hours": true},
    {"code": "42", "table": "B", "description": "HE 50%", "include_value": true, "count_hours": true},
    {"code": "45", "table": "", "description": "HE 100%", "include_value": true, "count_hours": true},
    {"code": "94", "table": "", "description": "Reflexo", "include_value": true, "count_hours": false},
    {"code": "22", "table": "", "description": "Adicional", "include_value": true, "count_hours": false}
  ],
  "expected": {
    "workers": 3, "workers_with_value": 2, "rows": 45,
    "value": "191.49", "hours": "14.75", "additional": "8.61705", "final_amount": "200.10705",
    "by_matricula": {"0001": {"value": "142.79", "hours": "10.75"}}
  },
  "reference": {
    "sha256": "", "zero_filled_absent_rows": 25, "zero_filled_missing_quantities": 3,
    "zero_filled_worker_months": 3, "binary_noise_inputs": 1,
    "matricula_labels": [{"sheet": 4, "listed": ["201"], "source": ["200", "201"]}]
  },
  "variants": {
    "inclusive": {
      "divisor": 3,
      "applied_catalogs": ["Catálogo · Fonte · Perfil · 2026-01 a 2026-03"],
      "query": {
        "company_id": 1, "first": "2026-01", "last": "2026-03", "name": "", "cpf": "",
        "matricula": "", "status": null, "group": "person", "coverage": "with_remuneration",
        "overtime": "all", "sort": "name", "reference_profile": false, "catalog_id": null,
        "profile_id": null, "average_method": "inclusive", "rate": "0.045", "overrides": []
      }
    },
    "elapsed": {
      "divisor": 2,
      "applied_catalogs": ["Catálogo · Fonte · Perfil · 2026-01 a 2026-03"],
      "query": {
        "company_id": 1, "first": "2026-01", "last": "2026-03", "name": "", "cpf": "",
        "matricula": "", "status": null, "group": "person", "coverage": "with_remuneration",
        "overtime": "all", "sort": "name", "reference_profile": false, "catalog_id": null,
        "profile_id": null, "average_method": "elapsed", "rate": "0.045", "overrides": []
      }
    }
  }
}"#;

pub(super) fn spec_text() -> &'static str {
    SPEC
}

pub(super) fn specs() -> BTreeMap<String, Spec> {
    spec::read(SPEC).expect("valid fictional specification")
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("decimal literal")
}

pub(super) fn items(first: &str, last: &str) -> Vec<Remuneration> {
    ITEMS
        .iter()
        .filter(|item| (first..=last).contains(&item.1))
        .map(
            |&(cpf, period, matricula, code, table, quantity, amount)| Remuneration {
                cpf: cpf.into(),
                name: match cpf {
                    FIRST => Some("Pessoa Um".into()),
                    SECOND => Some("Pessoa Dois".into()),
                    _ => None,
                },
                relationship: None,
                source_group: None,
                matricula: (!matricula.is_empty()).then(|| matricula.into()),
                period: period.into(),
                code: code.into(),
                table: table.into(),
                quantity: (!quantity.is_empty()).then(|| decimal(quantity)),
                missing_quantity: quantity.is_empty(),
                amount: decimal(amount),
                natures: BTreeSet::from([nature(code).into()]),
                nature_missing: false,
            },
        )
        .collect()
}

fn nature(code: &str) -> &'static str {
    match code {
        "42" | "45" => "1003",
        "94" => "1012",
        "22" => "1205",
        _ => "1000",
    }
}

pub(super) fn model(spec: &Spec) -> Model {
    let mut findings = Findings::default();
    let items = items(&spec.query.first, &spec.query.last);
    let model = Model::build(spec, &items, &mut findings).expect("fictional model");
    assert!(findings.differences.is_empty(), "{findings:?}");
    model
}

pub(super) fn report(spec: &Spec, query: &Query) -> Result<CompleteReport> {
    let mut periods = BTreeSet::new();
    for item in ITEMS {
        periods.insert(item.1.to_owned());
    }
    let periods: Vec<_> = periods
        .into_iter()
        .filter(|period| *period >= query.first && *period <= query.last)
        .collect();
    let rules = spec
        .rubrics
        .iter()
        .map(|rubric| Rule {
            key: RubricKey {
                code: rubric.code.clone(),
                table: (!rubric.table.is_empty()).then(|| rubric.table.clone()),
            },
            first: "2025-01".into(),
            last: None,
            description: rubric.description.clone(),
            include_value: Some(rubric.include_value),
            count_hours: Some(rubric.count_hours),
            company_exception: false,
            nature: Some(nature(&rubric.code).into()),
            provenance: None,
        })
        .collect();
    let input = Dataset {
        company: CompanyOption {
            id: 1,
            name: spec.company_name.clone(),
        },
        company_periods: periods.clone(),
        catalogs: vec![AppliedCatalog {
            catalog_id: 1,
            catalog: "Catálogo".into(),
            source: "Fonte".into(),
            profile_id: Some(1),
            profile: Some("Perfil".into()),
            first: query.first.clone(),
            last: query.last.clone(),
        }],
        registrations: Vec::new(),
        remuneration: items(&query.first, &query.last),
        rules,
        pending: Vec::new(),
    };
    calculate_all(query, periods, input)
}

pub(super) fn export(spec: &Spec, query: &Query) -> Result<Vec<u8>> {
    crate::consultation_export::xlsx(
        query,
        &report(spec, query)?,
        crate::consultation_export::Metadata {
            timestamp: "2026-10-01T18:00:00Z".into(),
            employer_kind: Some(spec.employer.kind.clone()),
            employer_number: Some(spec.employer.number.clone()),
            cnpj: None,
            establishments: vec!["00123456000271".into()],
        },
    )
}

/// Position of one detail row in a generated or reference worksheet.
pub(super) fn find_row(book: &Book, sheet: usize, row: &[(u32, &str)]) -> u32 {
    (0..200)
        .find(|&at| {
            row.iter()
                .all(|&(col, text)| book.text(sheet, at, col).unwrap_or_default() == text)
        })
        .expect("row in fixture")
}

enum Cell {
    Text(String),
    Number(f64),
    /// A date serial shown as a competence, as the reference stores it.
    Competence(f64),
    Formula(String),
}

#[derive(Default)]
struct Plan(Vec<(String, BTreeMap<(u32, u32), Cell>)>);

impl Plan {
    fn sheet(&mut self, name: &str) {
        self.0.push((name.into(), BTreeMap::new()));
    }

    fn put(&mut self, row: u32, col: u32, cell: Cell) {
        self.0.last_mut().unwrap().1.insert((row, col), cell);
    }

    fn text(&mut self, row: u32, col: u32, text: &str) {
        self.put(row, col, Cell::Text(text.into()));
    }

    fn formula(&mut self, row: u32, col: u32, text: String) {
        self.put(row, col, Cell::Formula(text));
    }

    fn write(&self, results: &BTreeMap<At, String>) -> Result<Vec<u8>> {
        let mut workbook = Workbook::new();
        for (index, (name, cells)) in self.0.iter().enumerate() {
            let sheet: &mut Worksheet = workbook.add_worksheet().set_name(name)?;
            for (&(row, col), cell) in cells {
                match cell {
                    Cell::Text(text) => sheet.write_string(row, col as u16, text)?,
                    Cell::Number(value) => sheet.write_number(row, col as u16, *value)?,
                    Cell::Competence(serial) => {
                        let format = Format::new().set_num_format("mm/yyyy");
                        sheet.write_number_with_format(row, col as u16, *serial, &format)?
                    }
                    Cell::Formula(text) => {
                        let at = At {
                            sheet: index,
                            row,
                            col,
                        };
                        let result = results.get(&at).cloned().unwrap_or_default();
                        let formula = Formula::new(text).set_result(result);
                        sheet.write_formula(row, col as u16, formula)?
                    }
                };
            }
        }
        Ok(workbook.save_to_buffer()?)
    }
}

/// Write the layout of the reference workbook without using the validator's
/// description of it. Stored results come from a fresh evaluation.
pub(super) fn reference(spec: &Spec) -> Result<Vec<u8>> {
    let model = model(spec).by_code()?;
    let codes = ["42", "45", "94", "22"];
    let texts = ["HE 50%", "HE 100%", "Reflexo", "Adicional"];
    let serials = [46023.0, 46054.0, 46082.0];
    let periods = ["2026-01", "2026-02", "2026-03"];
    let label = "01/2026 a 03/2026";
    let workers = [
        ("PESSOA UM", "PESSOA UM", FIRST, "012.345.678-90", "0001"),
        (
            "PESSOA DOIS",
            "PESSOA DOIS",
            SECOND,
            "000.000.000-02",
            "201",
        ),
        (
            "000.000.000-03",
            "(sem nome: CPF não consta)",
            THIRD,
            "000.000.000-03",
            "",
        ),
    ];
    let short = |heading: &str| {
        if heading.starts_with('(') {
            "(sem nome)".to_owned()
        } else {
            heading.to_owned()
        }
    };
    let mut plan = Plan::default();
    plan.sheet("Leia-me");
    plan.text(0, 0, &format!("Leia-me – horas extras eSocial {label}"));
    plan.text(2, 0, "Período");
    plan.text(2, 1, &format!("Competências (perApur) de {label}."));
    plan.text(3, 0, "Rubricas incluídas");
    plan.text(
        3,
        1,
        "42 (HE 50%), 45 (HE 100%), 94 (reflexo) e 22 (adicional).",
    );
    plan.text(4, 0, "Valores");
    plan.text(4, 1, "Mês sem lançamento aparece zerado.");

    plan.sheet("Rubricas");
    plan.text(0, 0, "Rubricas consideradas");
    plan.text(1, 0, "Altere só as colunas C e D.");
    for (col, text) in [
        "Cód.",
        "Descrição (conforme a folha)",
        "Incluir no valor (1/0)",
        "Conta horas (1/0)",
        "Evidência / observação",
        "Total no período (R$)",
    ]
    .iter()
    .enumerate()
    {
        plan.text(3, col as u32, text);
    }
    let sums = |amounts: char, range: char, wanted: &str, name: &str| {
        format!(
            "SUMIFS('{name}'!${amounts}$7:${amounts}$18,'{name}'!${range}$7:${range}$18,{wanted})"
        )
    };
    for (index, code) in codes.iter().enumerate() {
        let row = 4 + index as u32;
        plan.put(row, 0, Cell::Number(code.parse()?));
        plan.text(row, 1, texts[index]);
        plan.put(row, 2, Cell::Number(1.0));
        plan.put(row, 3, Cell::Number(if index < 2 { 1.0 } else { 0.0 }));
        plan.text(row, 4, "Descrição conforme a folha.");
        let wanted = format!("$A{}", row + 1);
        let parts: Vec<_> = workers
            .iter()
            .map(|worker| sums('E', 'B', &wanted, worker.0))
            .collect();
        plan.formula(row, 5, parts.join("+"));
    }
    plan.text(9, 0, "Descrições informadas pelo usuário.");

    for (name, heading, cpf, shown, matricula) in workers {
        plan.sheet(name);
        plan.text(0, 0, &format!("Horas extras e reflexos – {label}"));
        for (row, title, value) in [
            (1, "Funcionário", heading),
            (2, "CPF", shown),
            (3, "Matrícula", matricula),
        ] {
            plan.text(row, 0, title);
            if !value.is_empty() {
                plan.text(row, 1, value);
            }
        }
        for (col, text) in [
            "Competência",
            "Cód. rubrica",
            "Descrição",
            "Horas",
            "Valor (R$)",
            "Incluir (1/0)",
            "Conta horas (1/0)",
            "Valor considerado (R$)",
            "Horas consideradas",
        ]
        .iter()
        .enumerate()
        {
            plan.text(5, col as u32, text);
        }
        for (month, period) in periods.iter().enumerate() {
            for (index, code) in codes.iter().enumerate() {
                let row = 6 + (month * 4 + index) as u32;
                let n = row + 1;
                let key = Key {
                    code: (*code).into(),
                    table: String::new(),
                };
                let raw = model.raw(cpf, period, &key);
                let quantity = raw.quantity.unwrap_or_default().to_string().parse()?;
                let mut value: f64 = raw.value.to_string().parse()?;
                if value == 8.36 {
                    // The next double after 8.36, as a sum of doubles can produce.
                    value = 8.36_f64.next_up();
                }
                plan.put(row, 0, Cell::Competence(serials[month]));
                plan.put(row, 1, Cell::Number(code.parse()?));
                plan.put(row, 3, Cell::Number(quantity));
                plan.put(row, 4, Cell::Number(value));
                for (col, source) in [(2, 'B'), (5, 'C'), (6, 'D')] {
                    plan.formula(
                        row,
                        col,
                        format!("INDEX(Rubricas!${source}$5:${source}$8,MATCH(B{n},Rubricas!$A$5:$A$8,0))"),
                    );
                }
                plan.formula(row, 7, format!("E{n}*F{n}"));
                plan.formula(row, 8, format!("D{n}*G{n}"));
            }
        }
        plan.text(18, 0, "Total do período");
        for col in ['D', 'E', 'H', 'I'] {
            plan.formula(
                18,
                u32::from(col as u8 - b'A'),
                format!("SUM({col}7:{col}18)"),
            );
        }
        plan.text(20, 0, "Azul = extraído dos XMLs.");
    }

    let heads = |plan: &mut Plan, row| {
        for (col, text) in ["Funcionário", "CPF", "Matrícula"].iter().enumerate() {
            plan.text(row, col as u32, text);
        }
    };
    let people = |plan: &mut Plan, first: u32| {
        for (index, (_, heading, _, shown, matricula)) in workers.iter().enumerate() {
            let row = first + index as u32;
            plan.text(row, 0, &short(heading));
            plan.text(row, 1, shown);
            if !matricula.is_empty() {
                plan.text(row, 2, matricula);
            }
        }
        plan.text(first + 3, 0, "TOTAL GERAL");
    };
    plan.sheet("Totais");
    plan.text(0, 0, &format!("Total por funcionário – {label}"));
    plan.text(1, 0, "Valores em R$ (S-1200).");
    heads(&mut plan, 3);
    people(&mut plan, 4);
    for (index, serial) in serials.iter().enumerate() {
        plan.put(3, 3 + index as u32, Cell::Competence(*serial));
    }
    plan.text(3, 6, "Total período (R$)");
    plan.text(3, 7, "Total de horas");
    for (index, worker) in workers.iter().enumerate() {
        let row = 4 + index as u32;
        for col in 3..6 {
            let wanted = format!("{}$4", column_name(col));
            plan.formula(row, col, sums('H', 'A', &wanted, worker.0));
        }
        plan.formula(row, 6, format!("SUM(D{n}:F{n})", n = row + 1));
        plan.formula(row, 7, format!("'{}'!I19", worker.0));
    }
    for col in 3..8 {
        let name = column_name(col);
        plan.formula(7, col, format!("SUM({name}5:{name}7)"));
    }

    plan.sheet("Totais por rubrica");
    plan.text(0, 0, &format!("Total por rubrica – {label}"));
    plan.text(1, 0, "Soma por rubrica.");
    plan.text(2, 3, "Valor (R$)");
    plan.text(2, 8, "Horas");
    heads(&mut plan, 3);
    people(&mut plan, 5);
    for (first, count, amounts, top, below) in [
        (3, 4, 'H', "Total período (R$)", "Soma das rubricas"),
        (8, 2, 'I', "Total de horas", "Soma das horas"),
    ] {
        let total = first + count;
        plan.text(3, total, top);
        plan.text(4, total, below);
        for index in 0..count {
            let col = first + index;
            let wanted = format!("{}$4", column_name(col));
            plan.put(3, col, Cell::Number(codes[index as usize].parse()?));
            plan.formula(
                4,
                col,
                format!("INDEX(Rubricas!$B$5:$B$8,MATCH({wanted},Rubricas!$A$5:$A$8,0))"),
            );
            for (row, worker) in workers.iter().enumerate() {
                plan.formula(5 + row as u32, col, sums(amounts, 'B', &wanted, worker.0));
            }
        }
        for row in 5..8 {
            let (from, to) = (column_name(first), column_name(total - 1));
            plan.formula(row, total, format!("SUM({from}{n}:{to}{n})", n = row + 1));
        }
        for col in first..=total {
            let name = column_name(col);
            plan.formula(8, col, format!("SUM({name}6:{name}8)"));
        }
    }

    plan.sheet("Percentual 4,5%");
    plan.text(0, 0, &format!("Percentual aplicado – {label}"));
    plan.text(1, 0, "Base: aba Totais.");
    plan.text(2, 0, "Percentual aplicado (altere aqui)");
    plan.put(2, 1, Cell::Number(0.045));
    heads(&mut plan, 4);
    people(&mut plan, 5);
    for (col, text) in [
        (3, "Total período (R$)"),
        (4, "Valor do percentual (R$)"),
        (5, "Total + percentual (R$)"),
    ] {
        plan.text(4, col, text);
        let name = column_name(col);
        plan.formula(8, col, format!("SUM({name}6:{name}8)"));
    }
    for row in 5..8_u32 {
        let n = row + 1;
        plan.formula(row, 3, format!("Totais!G{row}"));
        plan.formula(row, 4, format!("D{n}*$B$3"));
        plan.formula(row, 5, format!("D{n}+E{n}"));
    }

    let draft = plan.write(&BTreeMap::new())?;
    let book = Book::read(&draft)?;
    let mut engine = Engine::new(&book);
    let mut results = BTreeMap::new();
    for (sheet, (_, cells)) in plan.0.iter().enumerate() {
        for (&(row, col), cell) in cells {
            if let Cell::Formula(text) = cell {
                let at = At { sheet, row, col };
                let value = match engine.value(at).with_context(|| text.clone())? {
                    Value::Number(value) => value.normalize().to_string(),
                    Value::Text(text) => text,
                    other => anyhow::bail!("unexpected fixture result {other:?}"),
                };
                results.insert(at, value);
            }
        }
    }
    plan.write(&results)
}

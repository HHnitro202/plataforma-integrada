use super::*;
use calamine::{open_workbook_from_rs, Data, DataType, Reader, Xlsx};
use std::io::Cursor;

fn item(index: u32, period: &str, table: &str, value: u32, hours: u32) -> Remuneration {
    Remuneration {
        cpf: format!("{index:011}"),
        name: Some(
            if index <= 2 {
                "tOTais"
            } else {
                "Nome / com : caracteres [inválidos] e texto excedente 📁"
            }
            .into(),
        ),
        relationship: None,
        source_group: None,
        matricula: Some(format!("{index:04}")),
        period: period.into(),
        code: "0042".into(),
        table: table.into(),
        quantity: Some(hours.into()),
        missing_quantity: false,
        amount: value.into(),
        natures: BTreeSet::from(["1003".into()]),
        nature_missing: false,
    }
}

fn payroll() -> Result<(Query, CompleteReport)> {
    let mut items = (1..=30)
        .map(|index| item(index, "2026-01", "B", 10, 2))
        .collect::<Vec<_>>();
    items.extend([
        item(1, "2026-01", "C", 2, 1),
        item(1, "2026-01", "A", 20, 3),
        item(1, "2026-01", "T", 30, 4),
        item(1, "2026-02", "A", 40, 7),
    ]);
    let mut irrelevant = item(1, "2026-01", "B", 50, 0);
    irrelevant.code = "SALARIO".into();
    irrelevant.natures = BTreeSet::from(["1000".into()]);
    items.push(irrelevant);
    let rule = |table: Option<&str>, first: &str, last: Option<&str>, value, hours| {
        module_esocial::consultation::Rule {
            key: RubricKey {
                code: "0042".into(),
                table: table.map(str::to_string),
            },
            first: first.into(),
            last: last.map(str::to_string),
            description: if table.is_none() {
                "Geral".into()
            } else {
                "Regra da tabela A".into()
            },
            include_value: Some(value),
            count_hours: Some(hours),
            company_exception: false,
            nature: Some("1003".into()),
            provenance: None,
        }
    };
    let query = Query {
        company_id: 1,
        first: "2026-01".into(),
        last: "2026-02".into(),
        page: 2,
        rate: Some(Decimal::new(45, 3)),
        overrides: vec![Inclusion {
            rubric: RubricKey {
                code: "0042".into(),
                table: Some("T".into()),
            },
            include_value: Some(false),
            count_hours: None,
        }],
        ..Query::default()
    };
    let periods = vec![query.first.clone(), query.last.clone()];
    let input = Dataset {
        company: CompanyOption {
            id: 1,
            name: "Empresa fictícia".into(),
        },
        company_periods: periods.clone(),
        catalogs: vec![],
        registrations: vec![],
        remuneration: items,
        pending: vec![],
        rules: vec![
            rule(None, "2026-01", None, true, true),
            rule(Some("A"), "2026-01", Some("2026-01"), false, true),
            rule(Some("A"), "2026-02", None, true, false),
        ],
    };
    let report = calculate_all(&query, periods, input)?;
    Ok((query, report))
}

fn metadata() -> Metadata {
    Metadata {
        timestamp: "2026-10-01T18:00:00Z".into(),
        employer_kind: Some("1".into()),
        employer_number: Some("00123456".into()),
        cnpj: Some("00123456000190".into()),
        establishments: vec!["00123456000271".into()],
    }
}

#[test]
fn writes_all_workers_with_auditable_values_formulas_and_monthly_coverage() -> Result<()> {
    let (query, report) = payroll()?;
    let bytes = xlsx(&query, &report, metadata())?;
    let mut book: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes))?;
    let names = book.sheet_names().to_vec();
    assert_eq!(&names[..2], ["Leia-me", "Rubricas"]);
    assert_eq!(&names[32..], ["Totais", "Totais por rubrica", "Percentual"]);
    assert_eq!(
        names
            .iter()
            .map(|name| name.to_lowercase())
            .collect::<BTreeSet<_>>()
            .len(),
        35
    );
    assert!(names
        .iter()
        .all(|name| name.encode_utf16().count() <= 31 && !name.contains(['/', ':', '[', ']'])));
    let instructions = book.worksheet_range("Leia-me")?;
    assert!(instructions
        .cells()
        .any(|(_, _, value)| value == &Data::String("00123456000190".into())));
    let totals = book.worksheet_range("Totais")?;
    assert_eq!(
        totals.get_value((31, 5)).and_then(DataType::as_f64),
        Some(342.0)
    );
    assert_eq!(
        totals.get_value((31, 6)).and_then(DataType::as_f64),
        Some(68.0)
    );
    assert_eq!(
        totals.get_value((31, 7)).and_then(DataType::as_f64),
        Some(2.0)
    );
    assert_eq!(
        totals.get_value((31, 8)).and_then(DataType::as_f64),
        Some(171.0)
    );
    let percentage = book.worksheet_range("Percentual")?;
    assert!(
        (percentage
            .get_value((31, 5))
            .and_then(DataType::as_f64)
            .unwrap()
            - 15.39)
            .abs()
            < 1e-10
    );
    assert!(book
        .worksheet_formula("Percentual")?
        .get_value((31, 5))
        .unwrap()
        .contains("D32*E32"));
    let by_rubric = book.worksheet_range("Totais por rubrica")?;
    let total = by_rubric.rows().last().unwrap();
    assert_eq!(total[5].as_f64(), Some(342.0));
    assert_eq!(total[6].as_f64(), Some(68.0));

    let workers = names[2..32]
        .iter()
        .map(|name| book.worksheet_range(name).map(|sheet| (name, sheet)))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (name, first) = workers
        .iter()
        .find(|(_, sheet)| sheet.get_value((1, 1)) == Some(&Data::String("00000000001".into())))
        .unwrap();
    assert_eq!(first.get_value((2, 1)), Some(&Data::String("0001".into())));
    let generic = first
        .rows()
        .find(|row| {
            row[0].get_string() == Some("2026-01")
                && row[1].get_string() == Some("0042")
                && row[9].get_string().unwrap_or("").is_empty()
        })
        .unwrap();
    assert_eq!(
        (
            generic[3].as_f64(),
            generic[4].as_f64(),
            generic[7].as_f64()
        ),
        (Some(3.0), Some(12.0), Some(12.0))
    );
    let recent = first
        .rows()
        .find(|row| row[0].get_string() == Some("2026-02") && row[9].get_string() == Some("A"))
        .unwrap();
    assert_eq!(
        (recent[7].as_f64(), recent[8].as_f64()),
        (Some(40.0), Some(0.0))
    );
    assert!(!first
        .cells()
        .any(|(_, _, value)| value.get_string() == Some("SALARIO")));
    assert!(book
        .worksheet_formula(name)?
        .get_value((5, 7))
        .unwrap()
        .contains("E6*F6"));
    assert!(book
        .worksheet_formula(name)?
        .get_value((5, 5))
        .unwrap()
        .contains("Rubricas"));
    let second = &workers
        .iter()
        .find(|(_, sheet)| sheet.get_value((1, 1)) == Some(&Data::String("00000000002".into())))
        .unwrap()
        .1;
    assert!(second
        .rows()
        .any(|row| row[0].get_string() == Some("2026-02")
            && row[10].get_string() == Some("Cobertura desconhecida")));
    Ok(())
}

#[test]
fn rejects_unrepresented_values_duplicates_and_excessive_grids() -> Result<()> {
    let (query, mut report) = payroll()?;
    let lines = report.worker_lines.values_mut().next().unwrap();
    let duplicate = lines[0].clone();
    lines.push(duplicate);
    assert!(xlsx(&query, &report, metadata()).is_err());
    report.worker_lines.values_mut().next().unwrap().pop();
    report.summary.workers[0].totals.as_mut().unwrap().value += Decimal::ONE;
    assert!(xlsx(&query, &report, metadata()).is_err());
    let sample = report.summary.workers[0].clone();
    report.summary.workers.resize(1_001, sample);
    assert!(xlsx(&query, &report, metadata())
        .unwrap_err()
        .is::<ExportLimit>());
    Ok(())
}

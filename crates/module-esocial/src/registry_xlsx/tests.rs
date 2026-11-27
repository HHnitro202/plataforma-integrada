use super::*;
use std::io::Write;

const SAMPLE: &[u8] = include_bytes!("../../../../fixtures/synthetic/worker-registry.xlsx");

fn change_sheet(change: impl FnOnce(String) -> String) -> Vec<u8> {
    let mut input = zip::ZipArchive::new(Cursor::new(SAMPLE)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut change = Some(change);
    for index in 0..input.len() {
        let mut item = input.by_index(index).unwrap();
        let mut value = String::new();
        item.read_to_string(&mut value).unwrap();
        if item.name() == "xl/worksheets/sheet1.xml" {
            value = change.take().unwrap()(value);
        }
        output
            .start_file(item.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(value.as_bytes()).unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn maps_normalized_headers_independent_of_order_or_sheet_name() {
    let rows = parse(SAMPLE).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].row, 3);
    assert!(rows[0].issues.is_empty());
    let value = validate(&rows[0].input).ok().unwrap();
    assert_eq!(value.cpf, "01234567890");
    assert_eq!(value.matricula.as_deref(), Some("001"));
    assert_eq!(value.employer.number, "12345678");
    assert_eq!(value.establishment.unwrap().number, "12345678000190");
    assert_eq!(value.admission, NaiveDate::from_ymd_opt(2026, 2, 1));
    assert_eq!(
        value.salary,
        Some(Decimal::from_str_exact("1250.45").unwrap())
    );
    assert_eq!(value.hours, None);
    assert_eq!(value.termination, None);
    assert_eq!(value.suggested, Status::Active);
    assert_eq!(rows[0].input.status, None);
    assert!(!rows[0]
        .input
        .fields
        .values()
        .any(|value| value == "Não importar"));
}

#[test]
fn canonicalizes_formatted_workbook_identifiers_before_review() {
    let workbook = change_sheet(|xml| {
        xml.replace("01234567890", "012.345.678-90")
            .replace("12345678000190", "00.a1b.2c3/d4e5-98")
            .replace("12345678", "00.a1b.2c3")
    });
    let rows = parse(&workbook).unwrap();
    let input = &rows[0].input;
    assert_eq!(input.get(Field::Cpf), "01234567890");
    assert_eq!(input.get(Field::Matricula), "001");
    let worker = validate(input).ok().unwrap();
    assert_eq!(worker.employer.number, "00A1B2C3");
    assert_eq!(worker.establishment.unwrap().number, "00A1B2C3D4E598");

    let invalid = change_sheet(|xml| xml.replace("01234567890", "012.345/678-90"));
    let rows = parse(&invalid).unwrap();
    assert!(validate(&rows[0].input)
        .err()
        .unwrap()
        .iter()
        .any(|issue| issue.field == Field::Cpf));
}

#[test]
fn detects_missing_and_duplicate_headers() {
    let missing = change_sheet(|xml| xml.replace("CPF DO TRABALHADOR", "Outro"));
    assert!(parse(&missing).unwrap_err().to_string().contains("CPF"));
    let duplicate = change_sheet(|xml| xml.replace("Ignore esta coluna", "matrícula"));
    assert!(parse(&duplicate)
        .unwrap_err()
        .to_string()
        .contains("duplicado"));
}

#[test]
fn detects_lossy_identifiers_and_invalid_cells() {
    let ambiguous = change_sheet(|xml| {
        xml.replace(
            r#"<c r="B3" t="inlineStr"><is><t>01234567890</t></is></c>"#,
            r#"<c r="B3"><v>1234567890</v></c>"#,
        )
    });
    assert!(parse(&ambiguous).unwrap()[0]
        .issues
        .iter()
        .any(|issue| issue.field == Field::Cpf));
    let invalid = change_sheet(|xml| {
        xml.replace("01-02-2026", "31-02-2026")
            .replace("1250.45", "-1")
    });
    let errors = validate(&parse(&invalid).unwrap()[0].input).err().unwrap();
    assert!(errors.iter().any(|issue| issue.field == Field::Admission));
    assert!(errors.iter().any(|issue| issue.field == Field::Salary));
}

#[test]
fn protects_workbook_size_dimensions_and_formulas() {
    assert!(parse(&vec![0; MAX_WORKBOOK + 1]).is_err());
    assert!(parse(b"not an xlsx").is_err());
    let sparse = change_sheet(|xml| xml.replace("K3", "XFD1000000"));
    assert!(parse(&sparse).unwrap_err().to_string().contains("limite"));
    let formula = change_sheet(|xml| xml.replace("<v>1250.45</v>", "<f>1+1</f><v>2</v>"));
    assert!(parse(&formula)
        .unwrap_err()
        .to_string()
        .contains("Fórmulas"));
}

#[test]
#[ignore = "Requires a private XLSX path supplied explicitly"]
fn private_registry_aggregate() {
    let bytes = std::fs::read(std::env::var_os("REGISTRY_PRIVATE_XLSX").unwrap()).unwrap();
    let rows = parse(&bytes).unwrap();
    let mut workers = Vec::new();
    let mut errors = BTreeMap::new();
    for row in &rows {
        for issue in &row.issues {
            *errors.entry(issue.field.label()).or_insert(0) += 1;
        }
        match validate(&row.input) {
            Ok(worker) => workers.push(worker),
            Err(issues) => {
                for issue in issues {
                    *errors.entry(issue.field.label()).or_insert(0) += 1;
                }
            }
        }
    }
    assert!(errors.is_empty(), "Invalid field counts: {errors:?}");
    let people = workers
        .iter()
        .map(|w| w.cpf.as_str())
        .collect::<BTreeSet<_>>();
    let relationships = workers
        .iter()
        .map(|w| (&w.employer.number, &w.matricula))
        .collect::<BTreeSet<_>>();
    let employers = workers
        .iter()
        .map(|w| (&w.employer.kind, &w.employer.number))
        .collect::<BTreeSet<_>>();
    let sites = workers
        .iter()
        .filter_map(|w| {
            w.establishment
                .as_ref()
                .map(|site| (&site.kind, &site.number))
        })
        .collect::<BTreeSet<_>>();
    let aggregates = (
        rows.len(),
        people.len(),
        relationships.len(),
        employers.len(),
        sites.len(),
        people.iter().filter(|cpf| cpf.starts_with('0')).count(),
        workers.iter().filter(|w| w.termination.is_some()).count(),
    );
    assert_eq!(aggregates, (31, 31, 31, 1, 1, 14, 0));
    assert!(rows.iter().all(|r| r.input.status.is_none()));
    assert!(workers
        .iter()
        .all(|w| !matches!(w.suggested, Status::OnLeave | Status::Suspended)));
    println!("Workbook aggregates [rows, people, relationships, employers, establishments, leading-zero CPFs, termination dates] = {aggregates:?}.");
}

#[test]
fn accepts_missing_matricula_without_turning_bad_values_into_missing_identifiers() {
    let source = change_sheet(|xml| xml.replace("Matricula", "Outro campo"));
    let row = parse(&source).unwrap().pop().unwrap();
    assert!(row.issues.is_empty());
    assert!(validate(&row.input).ok().unwrap().matricula.is_none());

    let source = change_sheet(|xml| {
        xml.replace(
            r#"<c r="C3" t="inlineStr"><is><t>001</t></is></c>"#,
            r#"<c r="C3"><v>1</v></c>"#,
        )
    });
    let row = parse(&source).unwrap().pop().unwrap();
    assert!(row
        .issues
        .iter()
        .any(|issue| issue.field == Field::Matricula));
    let mut long = row.input;
    long.fields.insert(Field::Matricula, "A".repeat(31));
    assert!(validate(&long)
        .err()
        .unwrap()
        .iter()
        .any(|issue| issue.field == Field::Matricula));
}

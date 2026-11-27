//! Vendor-neutral import based on a bounded table with named headers.
use crate::{
    registry_xlsx::{header, preflight, MAX_ROWS, MAX_WORKBOOK},
    rubrics::{Definition, PreviewRow, Switches},
};
use anyhow::{ensure, Context, Result};
use calamine::{open_workbook_from_rs, Data, Reader, Xlsx};
use std::{collections::BTreeMap, io::Cursor};

const HEADERS: [&str; 10] = [
    "Código",
    "Tabela",
    "Descrição",
    "Natureza",
    "Tipo",
    "Início",
    "Fim",
    "Ativa",
    "Incluir valor",
    "Contar horas",
];
const REQUIRED: [usize; 3] = [0, 2, 5];

pub fn template() -> String {
    format!("\u{feff}{}\r\n", HEADERS.join(";"))
}

fn mapping<'a>(labels: impl Iterator<Item = &'a str>) -> Result<Option<BTreeMap<usize, usize>>> {
    let mut fields = BTreeMap::new();
    let mut duplicate = false;
    for (i, value) in labels.enumerate() {
        if let Some(field) = HEADERS
            .iter()
            .position(|name| header(name) == header(value))
        {
            duplicate |= fields.insert(field, i).is_some();
        }
    }
    if !REQUIRED.iter().all(|field| fields.contains_key(field)) {
        return Ok(None);
    }
    ensure!(!duplicate, "O cabeçalho contém colunas duplicadas.");
    Ok(Some(fields))
}

fn flag(text: &str) -> Option<bool> {
    match header(text).as_str() {
        "sim" | "1" | "true" => Some(true),
        "nao" | "0" | "false" => Some(false),
        _ => None,
    }
}

fn row(
    number: usize,
    columns: &BTreeMap<usize, usize>,
    cell: impl Fn(usize, usize) -> Option<String>,
) -> PreviewRow {
    let mut values: [String; 10] = Default::default();
    let mut issues = Vec::new();
    for (&field, &index) in columns {
        match cell(field, index) {
            Some(text) if text.len() <= 300 => values[field] = text.trim().to_owned(),
            _ => issues.push(format!(
                "{}: informe o valor em texto, sem perda de caracteres.",
                HEADERS[field]
            )),
        }
    }
    let [code, table, description, nature, kind, first, last, active, money, hours] = values;
    let option = |value: String| (!value.is_empty()).then_some(value);
    let active = if active.is_empty() {
        true
    } else {
        flag(&active).unwrap_or_else(|| {
            issues.push("Ativa: use Sim ou Não.".into());
            true
        })
    };
    let switches = if money.is_empty() && hours.is_empty() {
        None
    } else {
        match (flag(&money), flag(&hours)) {
            (Some(include_value), Some(count_hours)) => Some(Switches {
                include_value,
                count_hours,
            }),
            _ => {
                issues.push("Informe Sim ou Não para as duas inclusões do perfil.".into());
                None
            }
        }
    };
    PreviewRow {
        row: number,
        switches,
        issues,
        unchanged: false,
        definition: Definition {
            code,
            table,
            description,
            nature: option(nature),
            kind: option(kind),
            first,
            last: option(last),
            active,
            ..Definition::default()
        },
    }
}

pub fn parse(bytes: &[u8]) -> Result<Vec<PreviewRow>> {
    ensure!(
        bytes.len() <= MAX_WORKBOOK,
        "O arquivo excede o limite de 8 MiB."
    );
    let result = if bytes.starts_with(b"PK\x03\x04") {
        xlsx(bytes)?
    } else {
        csv(bytes)?
    };
    ensure!(
        !result.is_empty() && result.len() <= MAX_ROWS,
        "Informe de 1 a 500 rubricas por arquivo."
    );
    Ok(result)
}

fn csv(bytes: &[u8]) -> Result<Vec<PreviewRow>> {
    let input = std::str::from_utf8(bytes).context("Use um CSV em UTF-8 ou um XLSX válido.")?;
    let input = input.trim_start_matches('\u{feff}');
    let mut selected = None;
    for separator in [b';', b',', b'\t'] {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(separator)
            .from_reader(input.as_bytes());
        let labels = reader.headers().context("Cabeçalho CSV inválido.")?;
        if let Some(columns) = mapping(labels.iter())? {
            selected = Some((reader, columns));
            break;
        }
    }
    let (mut reader, fields) =
        selected.context("Informe as colunas Código, Descrição e Início.")?;
    let mut rows = Vec::new();
    for entry in reader.records() {
        let entry = entry.context("Linha CSV inválida ou com número de colunas divergente.")?;
        if fields
            .values()
            .all(|index| entry.get(*index).is_none_or(|cell| cell.trim().is_empty()))
        {
            continue;
        }
        let number = entry
            .position()
            .map_or(rows.len() + 2, |position| position.line() as usize);
        rows.push(row(number, &fields, |_, index| {
            entry.get(index).map(str::to_owned)
        }));
        ensure!(
            rows.len() <= MAX_ROWS,
            "O arquivo excede o limite de 500 rubricas."
        );
    }
    Ok(rows)
}

fn xlsx(bytes: &[u8]) -> Result<Vec<PreviewRow>> {
    preflight(bytes)?;
    let mut book: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).context("XLSX inválido.")?;
    let mut selected = None;
    for name in book.sheet_names().to_owned() {
        let sheet = book.worksheet_range(&name).context("Aba XLSX inválida.")?;
        for (index, cells) in sheet.rows().take(20).enumerate() {
            let Some(fields) = mapping(cells.iter().map(|cell| match cell {
                Data::String(text) => text.as_str(),
                _ => "",
            }))?
            else {
                continue;
            };
            ensure!(
                selected.is_none(),
                "Há mais de um cabeçalho de rubricas no XLSX."
            );
            let start = sheet.start().map_or(0, |(row, _)| row as usize);
            selected = Some(
                sheet
                    .rows()
                    .enumerate()
                    .skip(index + 1)
                    .filter(|(_, cells)| {
                        fields
                            .values()
                            .any(|i| !matches!(cells.get(*i), None | Some(Data::Empty)))
                    })
                    .map(|(offset, cells)| {
                        row(start + offset + 1, &fields, |field, index| {
                            match cells.get(index) {
                                None | Some(Data::Empty) => Some(String::new()),
                                Some(Data::String(text)) => Some(text.clone()),
                                Some(Data::Int(n)) if matches!(field, 3 | 4 | 7..=9) => {
                                    Some(n.to_string())
                                }
                                Some(Data::Float(n))
                                    if matches!(field, 3 | 4 | 7..=9)
                                        && n.is_finite()
                                        && n.fract() == 0.0 =>
                                {
                                    Some(n.to_string())
                                }
                                Some(Data::Bool(value)) if matches!(field, 7..=9) => {
                                    Some(value.to_string())
                                }
                                _ => None,
                            }
                        })
                    })
                    .collect(),
            );
        }
    }
    selected.context("Informe as colunas Código, Descrição e Início.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_reordered_csv_headers_and_quoted_values_without_losing_leading_zeroes() {
        let input="\u{feff}Início;Descrição;Código;Contar horas;Incluir valor\r\n2026-02;\"Adicional; fictício\";00042;Sim;Não\r\n";
        let rows = parse(input.as_bytes()).unwrap();
        assert_eq!(rows[0].definition.code, "00042");
        assert_eq!(rows[0].definition.description, "Adicional; fictício");
        assert_eq!(
            rows[0].switches,
            Some(Switches {
                include_value: false,
                count_hours: true
            })
        );
        assert!(
            parse("Código;Descrição;Início;Codigo\n42;Duplicado;2025-12;42".as_bytes()).is_err()
        );
        assert!(parse("Código;Descrição\n42;Sem vigência".as_bytes()).is_err());
    }
}

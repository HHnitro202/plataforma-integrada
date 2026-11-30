//! Workbook cells with their stored value and formula kept apart.
use anyhow::{ensure, Context, Result};
use calamine::{open_workbook_from_rs, Data, DataType, Reader, SheetVisible, Xlsx};
use module_esocial::model::Decimal;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
};

/// Zero-based sheet, row and column.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct At {
    pub sheet: usize,
    pub row: u32,
    pub col: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Stored {
    #[default]
    Blank,
    Number(Decimal),
    Text(String),
    Other(String),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Cell {
    pub stored: Stored,
    pub formula: Option<String>,
}

pub(super) struct Sheet {
    pub name: String,
    pub cells: BTreeMap<(u32, u32), Cell>,
}

pub(super) struct Book {
    pub sheets: Vec<Sheet>,
}

pub(super) fn column_name(mut col: u32) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (col % 26) as u8) as char);
        if col < 26 {
            return name;
        }
        col = col / 26 - 1;
    }
}

pub(super) fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", column_name(col), row + 1)
}

impl Book {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 32 * 1024 * 1024, "Workbook exceeds 32 MiB");
        let mut archive =
            zip::ZipArchive::new(Cursor::new(bytes)).context("Workbook is not an XLSX archive")?;
        ensure!(archive.len() <= 2_048, "Workbook has too many entries");
        let mut expanded = 0_u64;
        for index in 0..archive.len() {
            expanded = expanded.saturating_add(archive.by_index_raw(index)?.size());
        }
        ensure!(
            expanded <= 256 * 1024 * 1024,
            "Workbook exceeds the expansion limit"
        );
        let mut xlsx: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes))
            .map_err(|_| anyhow::anyhow!("Cannot read the workbook"))?;
        let mut names = BTreeSet::new();
        let mut sheets = Vec::new();
        for (index, sheet) in xlsx.sheets_metadata().to_owned().into_iter().enumerate() {
            let number = index + 1;
            ensure!(
                sheet.visible == SheetVisible::Visible,
                "Worksheet {number} is hidden"
            );
            ensure!(
                names.insert(sheet.name.to_lowercase()),
                "Worksheet {number} repeats a name"
            );
            let values = xlsx
                .worksheet_range(&sheet.name)
                .map_err(|_| anyhow::anyhow!("Cannot read worksheet {number}"))?;
            let formulas = xlsx
                .worksheet_formula(&sheet.name)
                .map_err(|_| anyhow::anyhow!("Cannot read formulas of worksheet {number}"))?;
            let mut cells = BTreeMap::<_, Cell>::new();
            let (row0, col0) = values.start().unwrap_or_default();
            for (row, col, data) in values.used_cells() {
                let stored = stored(data)?;
                if stored != Stored::Blank {
                    let at = (row0 + row as u32, col0 + col as u32);
                    cells.entry(at).or_default().stored = stored;
                }
            }
            let (row0, col0) = formulas.start().unwrap_or_default();
            for (row, col, text) in formulas.used_cells() {
                if !text.is_empty() {
                    let at = (row0 + row as u32, col0 + col as u32);
                    cells.entry(at).or_default().formula = Some(text.clone());
                }
            }
            sheets.push(Sheet {
                name: sheet.name,
                cells,
            });
        }
        Ok(Self { sheets })
    }

    pub fn cell(&self, at: At) -> Option<&Cell> {
        self.sheets.get(at.sheet)?.cells.get(&(at.row, at.col))
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.sheets
            .iter()
            .position(|sheet| sheet.name.to_lowercase() == name)
    }

    /// Location without the worksheet name, which can identify a worker.
    pub fn place(&self, at: At) -> String {
        format!("sheet {} {}", at.sheet + 1, cell_name(at.row, at.col))
    }

    /// Typed text. Formulas and numbers do not count as text.
    pub fn text(&self, sheet: usize, row: u32, col: u32) -> Option<&str> {
        match self.cell(At { sheet, row, col }) {
            Some(Cell {
                stored: Stored::Text(text),
                formula: None,
            }) => Some(text),
            _ => None,
        }
    }
}

fn stored(data: &Data) -> Result<Stored> {
    Ok(match data {
        Data::Empty => Stored::Blank,
        Data::String(text) if text.is_empty() => Stored::Blank,
        Data::String(text) => Stored::Text(text.clone()),
        Data::Float(_) | Data::Int(_) | Data::DateTime(_) => {
            let number = match data {
                // The serial number behind a date format.
                Data::DateTime(date) => date.as_f64(),
                _ => data.as_f64().context("Unreadable numeric cell")?,
            };
            ensure!(number.is_finite(), "Numeric cell is not finite");
            let text = number.to_string();
            Stored::Number(
                Decimal::from_str_exact(&text)
                    .or_else(|_| text.parse())
                    .context("Numeric cell exceeds decimal precision")?,
            )
        }
        other => Stored::Other(format!("{other:?}")),
    })
}

#[test]
fn names_cells_past_the_first_alphabet() {
    assert_eq!(cell_name(0, 0), "A1");
    assert_eq!(cell_name(9, 25), "Z10");
    assert_eq!(cell_name(9, 26), "AA10");
    assert_eq!(cell_name(0, 702), "AAA1");
}

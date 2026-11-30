//! Targeted changes to a workbook package that leave every other byte alone.
use super::package::cell_name;
use anyhow::{Context, Result};
use std::io::{Cursor, Read, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub(super) struct Package {
    entries: Vec<(String, Vec<u8>)>,
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Byte range of one cell element.
fn find(xml: &str, name: &str) -> Option<(usize, usize)> {
    let start = xml.find(&format!("<c r=\"{name}\""))?;
    let tag = start + xml[start..].find('>')?;
    if xml[..tag].ends_with('/') {
        return Some((start, tag + 1));
    }
    Some((start, tag + xml[tag..].find("</c>")? + "</c>".len()))
}

impl Package {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))?;
        let mut entries = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            let mut content = Vec::new();
            entry.read_to_end(&mut content)?;
            entries.push((entry.name().to_owned(), content));
        }
        Ok(Self { entries })
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in &self.entries {
            archive.start_file(name.as_str(), SimpleFileOptions::default())?;
            archive.write_all(content)?;
        }
        Ok(archive.finish()?.into_inner())
    }

    /// Change one part. The change must have an effect.
    pub fn part(&mut self, name: &str, change: impl FnOnce(String) -> String) {
        let entry = self
            .entries
            .iter_mut()
            .find(|(entry, _)| entry == name)
            .unwrap_or_else(|| panic!("no part {name}"));
        let before = String::from_utf8(entry.1.clone()).expect("XML part");
        let after = change(before.clone());
        assert_ne!(before, after, "change to {name} had no effect");
        entry.1 = after.into_bytes();
    }

    fn sheet(&mut self, sheet: usize, change: impl FnOnce(String) -> String) {
        self.part(&format!("xl/worksheets/sheet{}.xml", sheet + 1), change);
    }

    fn cell(&mut self, sheet: usize, row: u32, col: u32, change: impl FnOnce(&str) -> String) {
        let name = cell_name(row, col);
        self.sheet(sheet, |xml| {
            let (start, end) = find(&xml, &name).unwrap_or_else(|| panic!("no cell {name}"));
            format!(
                "{}{}{}",
                &xml[..start],
                change(&xml[start..end]),
                &xml[end..]
            )
        });
    }

    /// Replace a typed number or the stored result of a formula.
    pub fn stored(&mut self, sheet: usize, row: u32, col: u32, value: &str) {
        self.cell(sheet, row, col, |cell| {
            let start = cell.find("<v>").expect("stored value") + 3;
            let end = cell.find("</v>").expect("stored value");
            format!("{}{value}{}", &cell[..start], &cell[end..])
        });
    }

    /// Replace a formula and keep its stored result.
    pub fn formula(&mut self, sheet: usize, row: u32, col: u32, text: &str) {
        self.cell(sheet, row, col, |cell| {
            let start = cell.find("<f>").expect("formula") + 3;
            let end = cell.find("</f>").expect("formula");
            format!("{}{}{}", &cell[..start], escape(text), &cell[end..])
        });
    }

    /// Replace a formula with its stored result as a typed constant.
    pub fn constant(&mut self, sheet: usize, row: u32, col: u32) {
        self.cell(sheet, row, col, |cell| {
            let start = cell.find("<f>").expect("formula");
            let end = cell.find("</f>").expect("formula") + 4;
            format!("{}{}", &cell[..start], &cell[end..])
        });
    }

    pub fn text(&mut self, sheet: usize, row: u32, col: u32, text: &str) {
        let name = cell_name(row, col);
        self.cell(sheet, row, col, |_| {
            format!(
                "<c r=\"{name}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                escape(text)
            )
        });
    }

    pub fn remove(&mut self, sheet: usize, row: u32, col: u32) {
        self.cell(sheet, row, col, |_| String::new());
    }

    /// Add a row of text cells below the existing data.
    pub fn append(&mut self, sheet: usize, row: u32, cells: &[(u32, &str)]) {
        let body: String = cells
            .iter()
            .map(|&(col, text)| {
                let name = cell_name(row, col);
                match text.parse::<f64>() {
                    Ok(_) if col > 2 => format!("<c r=\"{name}\"><v>{text}</v></c>"),
                    _ => format!(
                        "<c r=\"{name}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                        escape(text)
                    ),
                }
            })
            .collect();
        self.sheet(sheet, |xml| {
            xml.replace(
                "</sheetData>",
                &format!("<row r=\"{}\">{body}</row></sheetData>", row + 1),
            )
        });
    }

    /// Remove every stored formula result, so a reader has to calculate.
    pub fn strip_results(&mut self) -> Result<usize> {
        let mut stripped = 0;
        for (name, content) in &mut self.entries {
            if !name.starts_with("xl/worksheets/") || !name.ends_with(".xml") {
                continue;
            }
            let xml = std::str::from_utf8(content).context("worksheet is not UTF-8")?;
            let mut out = String::with_capacity(xml.len());
            let mut rest = xml;
            while let Some(start) = rest.find("</f><v>") {
                let keep = start + "</f>".len();
                out.push_str(&rest[..keep]);
                let end = rest[keep..].find("</v>").context("unterminated value")?;
                rest = &rest[keep + end + "</v>".len()..];
                stripped += 1;
            }
            out.push_str(rest);
            *content = out.into_bytes();
        }
        Ok(stripped)
    }
}

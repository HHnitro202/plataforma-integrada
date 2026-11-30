//! Recalculation by a second engine, starting without any stored result.
//!
//! Spreadsheet applications may reuse stored results when they open a file, so
//! a converted copy proves nothing by itself. Results are removed first, and a
//! deliberately corrupted control must be noticed in the same run.
use super::{
    edit::Package,
    findings::tolerance,
    fixture,
    package::{Book, Stored},
};
use anyhow::{bail, ensure, Context, Result};
use std::{path::Path, process::Command};

#[derive(Debug)]
struct Outcome {
    formulas: usize,
    differences: usize,
}

fn recalculate(bytes: &[u8], profile: &Path) -> Result<Outcome> {
    let mut package = Package::read(bytes)?;
    let stripped = package.strip_results()?;
    let original = Book::read(bytes)?;
    let formulas: usize = original
        .sheets
        .iter()
        .flat_map(|sheet| sheet.cells.values())
        .filter(|cell| cell.formula.is_some() && cell.stored != Stored::Blank)
        .count();
    ensure!(
        stripped >= formulas && formulas > 0,
        "only {stripped} of {formulas} stored results were removed"
    );
    let input = package.write()?;
    ensure!(
        Book::read(&input)?
            .sheets
            .iter()
            .flat_map(|sheet| sheet.cells.values())
            .all(|cell| cell.formula.is_none() || cell.stored == Stored::Blank),
        "a stored result survived"
    );
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("input.xlsx"), input)?;
    let program = std::env::var("SOFFICE").unwrap_or_else(|_| "soffice".into());
    let output = Command::new(&program)
        .arg(format!(
            "-env:UserInstallation=file://{}",
            profile.display()
        ))
        .args(["--headless", "--convert-to", "xlsx:Calc MS Excel 2007 XML"])
        .arg("--outdir")
        .arg(folder.path().join("out"))
        .arg(folder.path().join("input.xlsx"))
        .output()
        .with_context(|| format!("Cannot run {program}"))?;
    ensure!(output.status.success(), "{program} failed");
    let fresh = Book::read(&std::fs::read(folder.path().join("out/input.xlsx"))?)?;
    let mut outcome = Outcome {
        formulas: 0,
        differences: 0,
    };
    for (sheet, calculated) in original.sheets.iter().zip(&fresh.sheets) {
        for (at, cell) in &sheet.cells {
            if cell.formula.is_none() || cell.stored == Stored::Blank {
                continue;
            }
            outcome.formulas += 1;
            let result = calculated.cells.get(at).map(|cell| &cell.stored);
            let same = match (&cell.stored, result) {
                (Stored::Number(stored), Some(Stored::Number(result))) => {
                    (*stored - *result).abs() <= tolerance()
                }
                (Stored::Text(stored), Some(Stored::Text(result))) => stored == result,
                _ => false,
            };
            outcome.differences += usize::from(!same);
        }
    }
    Ok(outcome)
}

/// Multiply the first considered value that is not zero by zero, keeping its stored result.
fn corrupt(bytes: &[u8]) -> Result<Vec<u8>> {
    let book = Book::read(bytes)?;
    for (index, sheet) in book.sheets.iter().enumerate() {
        for (&(row, col), cell) in &sheet.cells {
            let n = row + 1;
            let nonzero = matches!(&cell.stored, Stored::Number(value) if !value.is_zero());
            if nonzero && cell.formula.as_deref() == Some(&format!("E{n}*F{n}")) {
                let mut package = Package::read(bytes)?;
                package.formula(index, row, col, &format!("E{n}*F{n}*0"));
                return package.write();
            }
        }
    }
    bail!("workbook has no considered value to corrupt")
}

pub(super) fn verify(name: &str, bytes: &[u8]) -> Result<()> {
    let profile = tempfile::tempdir()?;
    let control = recalculate(&corrupt(bytes)?, profile.path())?;
    ensure!(
        control.differences > 0,
        "{name}: the corrupted control was not noticed, so nothing was recalculated"
    );
    let outcome = recalculate(bytes, profile.path())?;
    println!(
        "{name}: {} formulas recalculated, {} differences. Corrupted control: {} differences.",
        outcome.formulas, outcome.differences, control.differences
    );
    ensure!(
        outcome.differences == 0,
        "{name}: recalculated results differ from the stored ones"
    );
    Ok(())
}

#[test]
#[ignore = "Requires LibreOffice"]
fn recalculates_fictional_workbooks() -> Result<()> {
    for (name, spec) in fixture::specs() {
        verify(
            &format!("export {name}"),
            &fixture::export(&spec, &spec.query()?)?,
        )?;
    }
    verify(
        "reference",
        &fixture::reference(&fixture::specs()["inclusive"])?,
    )
}

#[test]
#[ignore = "Requires LibreOffice and a private workbook"]
fn recalculates_private_workbook() -> Result<()> {
    let path = std::env::var_os("ESOCIAL_RECALC_XLSX").context("Set ESOCIAL_RECALC_XLSX")?;
    verify("private workbook", &std::fs::read(path)?)
}

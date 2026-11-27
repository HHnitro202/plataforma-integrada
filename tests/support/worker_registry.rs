//! Build a fictional registry workbook for tests without any local input files.

use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

pub const SHEET: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>Exemplo fictício</t></is></c></row>
<row r="2">
<c r="B2" t="inlineStr"><is><t>CPF DO TRABALHADOR</t></is></c>
<c r="C2" t="inlineStr"><is><t>Matricula</t></is></c>
<c r="D2" t="inlineStr"><is><t>Tipo de Inscrição do Empregador</t></is></c>
<c r="E2" t="inlineStr"><is><t>Número de Inscrição do Empregador</t></is></c>
<c r="F2" t="inlineStr"><is><t>Tipo de Inscrição do Estabelecimento</t></is></c>
<c r="G2" t="inlineStr"><is><t>Número de Inscrição do Estabelecimento</t></is></c>
<c r="H2" t="inlineStr"><is><t>Nome do Trabalhador</t></is></c>
<c r="I2" t="inlineStr"><is><t>Data de Admissão</t></is></c>
<c r="J2" t="inlineStr"><is><t>Salário Base</t></is></c>
<c r="K2" t="inlineStr"><is><t>Ignore esta coluna</t></is></c>
</row>
<row r="3">
<c r="A3"><v>1</v></c>
<c r="B3" t="inlineStr"><is><t>01234567890</t></is></c>
<c r="C3" t="inlineStr"><is><t>001</t></is></c>
<c r="D3"><v>1</v></c>
<c r="E3" t="inlineStr"><is><t>12345678</t></is></c>
<c r="F3"><v>1</v></c>
<c r="G3" t="inlineStr"><is><t>12345678000190</t></is></c>
<c r="H3" t="inlineStr"><is><t>Pessoa Fictícia</t></is></c>
<c r="I3" t="inlineStr"><is><t>01-02-2026</t></is></c>
<c r="J3"><v>1250.45</v></c>
<c r="K3" t="inlineStr"><is><t>Não importar</t></is></c>
</row>
</sheetData></worksheet>
"#;

pub fn workbook(sheet: &str) -> Vec<u8> {
    let entries = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>
"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>
"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Exemplo" sheetId="1" r:id="rId1"/></sheets></workbook>
"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>
"#,
        ),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in entries {
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(contents.as_bytes()).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

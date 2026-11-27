use super::*;
use std::{
    io::{Cursor, Write},
    path::PathBuf,
};
use zip::{write::SimpleFileOptions, ZipWriter};

const REMUNERATION: &str = include_str!("../../../../fixtures/synthetic/monthly-remuneration.xml");
const EXCLUSION: &str = include_str!("../../../../fixtures/synthetic/remuneration-exclusion.xml");
const COMPETENCE: &str = "2026-01";
const MATRICULA: &str = "9001";

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).unwrap()
}

fn archive(documents: &[&str]) -> Cursor<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (index, xml) in documents.iter().enumerate() {
        zip.start_file(format!("event-{index}.xml"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

fn preview_archive<R: Read + Seek>(
    archive: R,
    competence: &str,
    matricula: &str,
    rules: &[RubricRule],
    rate: Decimal,
) -> Result<PayrollPreview> {
    process(
        archive,
        &ProcessingRequest {
            competence: competence.into(),
            matricula: matricula.into(),
            additional_rate: rate,
        },
        rules,
    )
}

fn run(documents: &[&str]) -> Result<PayrollPreview> {
    preview_archive(
        archive(documents),
        COMPETENCE,
        MATRICULA,
        REFERENCE_PROFILE,
        parse_rate(None).unwrap(),
    )
}

#[test]
fn nested_zip_and_standalone_xml_match_the_plain_zip() {
    let inner = archive(&[REMUNERATION]);
    let mut outer = ZipWriter::new(Cursor::new(Vec::new()));
    outer
        .start_file("monthly.ZIP", SimpleFileOptions::default())
        .unwrap();
    outer.write_all(inner.get_ref()).unwrap();
    let expected = run(&[REMUNERATION]).unwrap();
    for input in [
        outer.finish().unwrap(),
        Cursor::new(REMUNERATION.as_bytes().to_vec()),
    ] {
        let preview = preview_archive(
            input,
            COMPETENCE,
            MATRICULA,
            REFERENCE_PROFILE,
            parse_rate(None).unwrap(),
        )
        .unwrap();
        assert_eq!(preview, expected);
    }
}

fn rubric<'a>(preview: &'a PayrollPreview, code: &str) -> &'a RubricBreakdown {
    preview
        .rubrics
        .iter()
        .find(|line| line.code == code)
        .unwrap()
}

#[test]
fn scoped_wrapper_aggregates_items_and_matches_receipt_natures_by_table() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/synthetic/monthly-remuneration.zip");
    let preview = preview(
        &fixture,
        COMPETENCE,
        MATRICULA,
        REFERENCE_PROFILE,
        parse_rate(None).unwrap(),
    )
    .unwrap();
    let overtime = rubric(&preview, "42");
    assert_eq!(overtime.raw_quantity, Some(decimal("0.30")));
    assert_eq!(overtime.raw_value, decimal("0.30"));
    assert_eq!(overtime.tables.len(), 2);
    assert_eq!(overtime.tables[0].table, "TAB-A");
    assert_eq!(overtime.tables[0].natures, BTreeSet::from(["1003".into()]));
    assert_eq!(
        overtime.tables[0].factors,
        BTreeSet::from([decimal("1.50")])
    );
    assert_eq!(overtime.tables[1].table, "TAB-B");
    assert_eq!(overtime.tables[1].natures, BTreeSet::from(["1004".into()]));
    assert_eq!(preview.totals.hours, decimal("0.30"));
    assert_eq!(preview.totals.value, decimal("1.11"));
    assert_eq!(preview.totals.additional_value, decimal("0.04995"));
    assert_eq!(preview.totals.value_with_additional, decimal("1.15995"));
    assert_eq!(preview.totals.value_with_additional_display, "1.16");
}

#[test]
fn missing_quantity_absent_rubric_and_missing_employee_are_distinct() {
    let preview = run(&[REMUNERATION]).unwrap();
    assert_eq!(preview.rubrics.len(), 7);
    let dsr = rubric(&preview, "94");
    assert_eq!(dsr.raw_quantity, None);
    assert_eq!(dsr.raw_value, decimal("0.70"));
    assert_eq!(dsr.considered_hours, Decimal::ZERO);
    let absent = rubric(&preview, "45");
    assert_eq!(absent.raw_quantity, Some(Decimal::ZERO));
    assert_eq!(absent.raw_value, Decimal::ZERO);
    assert!(absent.tables.is_empty());
    let error = preview_archive(
        archive(&[REMUNERATION]),
        COMPETENCE,
        "9999",
        REFERENCE_PROFILE,
        parse_rate(None).unwrap(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("no monthly S-1200 remuneration"));

    let missing_hours = REMUNERATION.replace("<pay:qtdRubr>0.10</pay:qtdRubr>", "");
    let preview = run(&[&missing_hours]).unwrap();
    assert_eq!(rubric(&preview, "42").raw_quantity, Some(decimal("0.20")));
    assert_eq!(preview.totals.hours, decimal("0.20"));
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("sem quantidade")));
}

#[test]
fn malformed_or_empty_financial_fields_fail_without_leaking_values() {
    for (field, original) in [
        ("qtdRubr", "0.10"),
        ("vrRubr", "0.10"),
        ("fatorRubr", "1.50"),
    ] {
        let tag = format!("<pay:{field}>{original}</pay:{field}>");
        for invalid in ["", "bad-value", "1_000", "1e2", "1<unexpected/>2"] {
            let xml =
                REMUNERATION.replacen(&tag, &format!("<pay:{field}>{invalid}</pay:{field}>"), 1);
            let message = run(&[&xml]).unwrap_err().to_string();
            assert!(message.contains(field), "{message}");
            assert!(!message.contains("bad-value"), "{message}");
        }
    }
}

#[test]
fn zero_rubric_totals_require_current_period_items() {
    let first_item = REMUNERATION.find("<pay:itensRemun>").unwrap();
    let contract_end = REMUNERATION.find("</pay:remunPerApur>").unwrap();
    let empty_contract = format!(
        "{}{}",
        &REMUNERATION[..first_item],
        &REMUNERATION[contract_end..]
    );
    assert!(run(&[&empty_contract])
        .unwrap_err()
        .to_string()
        .contains("no current-period remuneration items"));

    let unconfigured = REMUNERATION
        .replace("<pay:codRubr>42<", "<pay:codRubr>801<")
        .replace("<pay:codRubr>94<", "<pay:codRubr>802<")
        .replace("<pay:codRubr>22<", "<pay:codRubr>803<");
    let preview = run(&[&unconfigured]).unwrap();
    assert!(preview
        .rubrics
        .iter()
        .all(|line| line.raw_quantity == Some(Decimal::ZERO) && line.raw_value.is_zero()));
}

#[test]
fn hours_and_value_switches_are_independent() {
    let rules = [
        RubricRule {
            include_value: false,
            ..REFERENCE_PROFILE[0]
        },
        REFERENCE_PROFILE[5],
    ];
    let preview = preview_archive(
        archive(&[REMUNERATION]),
        COMPETENCE,
        MATRICULA,
        &rules,
        decimal("0.5"),
    )
    .unwrap();
    let hours_only = rubric(&preview, "42");
    assert_eq!(hours_only.considered_hours, decimal("0.30"));
    assert_eq!(hours_only.considered_value, Decimal::ZERO);
    let value_only = rubric(&preview, "22");
    assert_eq!(value_only.raw_quantity, Some(decimal("12.25")));
    assert_eq!(value_only.considered_hours, Decimal::ZERO);
    assert_eq!(value_only.considered_value, decimal("0.11"));
    assert_eq!(preview.totals.value, decimal("0.11"));
    assert_eq!(preview.totals.value_with_additional, decimal("0.165"));
    assert_eq!(preview.totals.value_with_additional_display, "0.17");
}

#[test]
fn identical_events_are_deduplicated_but_conflicting_events_are_rejected() {
    let preview = run(&[REMUNERATION, REMUNERATION]).unwrap();
    assert_eq!(preview.totals.value, decimal("1.11"));
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("uma única vez")));
    let conflicting = REMUNERATION.replace("<pay:vrRubr>0.20", "<pay:vrRubr>0.30");
    assert!(run(&[REMUNERATION, &conflicting])
        .unwrap_err()
        .to_string()
        .contains("conflicting S-1200"));
    let conflicting_receipt = REMUNERATION.replace("SYNTH-R-1", "SYNTH-R-2");
    assert!(run(&[REMUNERATION, &conflicting_receipt])
        .unwrap_err()
        .to_string()
        .contains("conflicting S-1200"));
    let different_event = conflicting_receipt.replace("SYNTH-REMUN-1", "SYNTH-REMUN-2");
    assert!(run(&[REMUNERATION, &different_event])
        .unwrap_err()
        .to_string()
        .contains("conflicting S-1200"));
}

#[test]
fn rejects_ambiguous_worker_or_employer() {
    for (existing, other) in [("00000000000", "11111111111"), ("00000000</", "11111111</")] {
        let ambiguous = REMUNERATION
            .replace(existing, other)
            .replace("SYNTH-REMUN-1", "SYNTH-REMUN-2")
            .replace("SYNTH-R-1", "SYNTH-R-2");
        assert!(run(&[REMUNERATION, &ambiguous])
            .unwrap_err()
            .to_string()
            .contains("ambiguous matrícula"));
    }
}

#[test]
fn rejects_unresolved_retifications_even_when_the_contract_was_removed() {
    let retification = REMUNERATION
        .replace(
            "<pay:indRetif>1</pay:indRetif>",
            "<pay:indRetif>2</pay:indRetif><pay:nrRecibo>SYNTH-R-1</pay:nrRecibo>",
        )
        .replace("SYNTH-REMUN-1", "SYNTH-REMUN-2")
        .replace("<nrRecibo>SYNTH-R-1", "<nrRecibo>SYNTH-R-2");
    assert!(run(&[&retification])
        .unwrap_err()
        .to_string()
        .contains("unsupported S-1200 retification"));
    let removed_contract = retification.replace("9001", "9003");
    assert!(run(&[REMUNERATION, &removed_contract])
        .unwrap_err()
        .to_string()
        .contains("unsupported S-1200 retification"));
    let rejected = retification.replace("<cdResposta>201", "<cdResposta>401");
    let preview = run(&[REMUNERATION, &rejected]).unwrap();
    assert!(preview
        .warnings
        .iter()
        .any(|warning| warning.contains("rejeitados")));
    let server_error = retification.replace("<cdResposta>201", "<cdResposta>301");
    assert!(run(&[REMUNERATION, &server_error])
        .unwrap_err()
        .to_string()
        .contains("unsupported S-1200 retification"));
}

#[test]
fn blocks_relevant_exclusions_and_ignores_rejected_or_unrelated_ones() {
    for exclusion in [
        EXCLUSION.to_owned(),
        EXCLUSION.replace("SYNTH-R-1", "SYNTH-UNAVAILABLE"),
    ] {
        assert!(run(&[REMUNERATION, &exclusion])
            .unwrap_err()
            .to_string()
            .contains("unsupported S-3000 exclusion"));
    }
    let unresolved = EXCLUSION.replace(
        "<processamento><cdResposta>201</cdResposta></processamento>",
        "",
    );
    assert!(run(&[REMUNERATION, &unresolved])
        .unwrap_err()
        .to_string()
        .contains("unsupported S-3000 exclusion"));
    let rejected = EXCLUSION.replace("<cdResposta>201", "<cdResposta>401");
    assert!(run(&[REMUNERATION, &rejected]).is_ok());
    let other_worker = EXCLUSION
        .replace("00000000000", "11111111111")
        .replace("SYNTH-R-1", "SYNTH-OTHER");
    assert!(run(&[REMUNERATION, &other_worker]).is_ok());
    let other_period = EXCLUSION
        .replace("2026-01", "2026-02")
        .replace("SYNTH-R-1", "SYNTH-OTHER");
    assert!(run(&[REMUNERATION, &other_period]).is_ok());
}

#[test]
fn requires_an_accepted_original_receipt_and_excludes_annual_events() {
    let no_receipt = REMUNERATION.replace("<nrRecibo>SYNTH-R-1</nrRecibo>", "");
    assert!(run(&[&no_receipt])
        .unwrap_err()
        .to_string()
        .contains("actual event receipt"));
    let wrong_receipt = REMUNERATION.replace(
        "<retornoEvento Id=\"SYNTH-REMUN-1\"",
        "<retornoEvento Id=\"SYNTH-WRONG\"",
    );
    assert!(run(&[&wrong_receipt])
        .unwrap_err()
        .to_string()
        .contains("differs from submitted event Id"));
    let rejected = REMUNERATION.replace("<cdResposta>201", "<cdResposta>401");
    assert!(run(&[&rejected])
        .unwrap_err()
        .to_string()
        .contains("no successfully processed"));
    let warned = REMUNERATION.replace("<cdResposta>201", "<cdResposta>202");
    assert!(run(&[&warned])
        .unwrap()
        .warnings
        .iter()
        .any(|warning| warning.contains("202")));
    let annual = REMUNERATION.replace("<pay:indApuracao>1", "<pay:indApuracao>2");
    assert!(run(&[&annual])
        .unwrap_err()
        .to_string()
        .contains("no monthly S-1200 remuneration"));
    assert!(run(&[REMUNERATION, &annual]).is_ok());
}

#[test]
fn precision_loss_is_an_error_and_rounding_is_for_display() {
    let unrepresentable = decimal("0.0000000000000000000000000001");
    let line = rubric(&run(&[REMUNERATION]).unwrap(), "22").considered_value;
    assert!(add(Decimal::MAX - Decimal::ONE, unrepresentable).is_err());
    let rules = [REFERENCE_PROFILE[5]];
    let error = preview_archive(
        archive(&[REMUNERATION]),
        COMPETENCE,
        MATRICULA,
        &rules,
        unrepresentable,
    )
    .unwrap_err();
    assert!(error.to_string().contains("decimal precision"));
    assert_eq!(line, decimal("0.11"));
}

//! Explicitly invoked checks of confidential local fixtures.
//!
//! Output can identify workers. Redirect it to a private file.
use super::{
    application, export,
    findings::Findings,
    model::Model,
    reference,
    source_audit::Archive,
    spec::{self, Spec},
};
use crate::consultation_http::{repository, validate};
use anyhow::{ensure, Context, Result};
use module_esocial::consultation::calculate_all;
use std::{collections::BTreeMap, path::PathBuf};

fn path(name: &str) -> Result<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .with_context(|| format!("Set {name}"))
}

fn specs() -> Result<BTreeMap<String, Spec>> {
    let text = std::fs::read_to_string(path("ESOCIAL_EXPECTED_SPEC")?)
        .context("Cannot read the expected specification")?;
    spec::read(&text)
}

fn archive(spec: &Spec) -> Result<Archive> {
    let mut archive = Archive::read(&path("ESOCIAL_REFERENCE_ARCHIVE")?)?;
    archive.restrict(&spec.authority())?;
    Ok(archive)
}

fn verbose() -> bool {
    std::env::var("ESOCIAL_REFERENCE_VERBOSE").as_deref() == Ok("1")
}

fn finish(stage: &str, findings: Findings) -> Result<()> {
    if verbose() {
        for difference in findings.differences.iter().take(200) {
            eprintln!("{stage} · {difference}");
        }
    }
    println!(
        "{stage}: {} differences, {} inputs and {} formulas with binary residue.",
        findings.differences.len(),
        findings.input_noise,
        findings.formula_noise
    );
    ensure!(findings.differences.is_empty(), "{stage} failed");
    Ok(())
}

#[test]
#[ignore = "Requires the private specification, archive and reference workbook"]
fn private_reference_matches_the_source() -> Result<()> {
    let bytes = std::fs::read(path("ESOCIAL_REFERENCE_XLSX")?)
        .context("Cannot read the reference workbook")?;
    for (name, spec) in specs()? {
        let mut findings = Findings::default();
        let items = archive(&spec)?.items(&spec.periods);
        let model = Model::build(&spec, &items, &mut findings)?;
        model.compare_expected(&spec, &mut findings)?;
        findings.absorb("reference", reference::validate(&spec, &model, &bytes)?);
        println!(
            "{name}: {} workers, {} rows.",
            model.workers.len(),
            model.workers.len() * model.periods.len() * model.keys.len()
        );
        finish(&format!("Reference {name}"), findings)?;
    }
    Ok(())
}

#[test]
#[ignore = "Requires the private specification, archive and an exported workbook"]
fn private_export_matches_the_source() -> Result<()> {
    let name = std::env::var("ESOCIAL_EXPECTED_VARIANT").context("Set ESOCIAL_EXPECTED_VARIANT")?;
    let spec = specs()?
        .remove(&name)
        .context("The specification has no such variant")?;
    let bytes = std::fs::read(path("ESOCIAL_EXPORTED_XLSX")?)
        .context("Cannot read the exported workbook")?;
    let mut findings = Findings::default();
    let items = archive(&spec)?.items(&spec.periods);
    let model = Model::build(&spec, &items, &mut findings)?;
    model.compare_expected(&spec, &mut findings)?;
    findings.absorb("export", export::validate(&spec, &model, None, &bytes)?);
    finish(&format!("Export {name}"), findings)
}

#[tokio::test]
#[ignore = "Requires the private specification, archive and read-only access to PostgreSQL"]
async fn private_publication_matches_the_source() -> Result<()> {
    verify_publication().await
}

async fn verify_publication() -> Result<()> {
    let pool = crate::db::connect().await?;
    for (name, spec) in specs()? {
        let mut findings = Findings::default();
        let archive = archive(&spec)?;
        archive
            .compare_publication(
                &pool,
                spec.query.company_id,
                &spec.authority(),
                &mut findings,
            )
            .await?;
        let source = Model::build(&spec, &archive.items(&spec.periods), &mut findings)?;
        source.compare_expected(&spec, &mut findings)?;
        let mut query = spec.query()?;
        let periods = validate(&mut query)
            .map_err(|_| anyhow::anyhow!("The application rejected the expected query"))?;
        findings.equal("Validated competences", &spec.periods, &periods);
        let (dataset, _, _) = repository::snapshot(&pool, &query, &periods)
            .await
            .map_err(|_| anyhow::anyhow!("Cannot read the published consultation"))?;
        let mut published = Model::build(&spec, &dataset.remuneration, &mut findings)?;
        if published.raw != source.raw {
            findings.fail("Published figures differ from the source");
        }
        compare_worker_evidence(&source, &published, &archive, &periods, &mut findings);
        let mut names = BTreeMap::new();
        for item in &dataset.remuneration {
            let name = item.name.clone();
            names.insert(
                item.cpf.clone(),
                name.unwrap_or_else(|| "Nome não cadastrado".into()),
            );
        }
        // Registered relationships are listed even without remuneration.
        for registration in &dataset.registrations {
            if let Some(worker) = published.workers.get_mut(&registration.cpf) {
                worker
                    .matriculas
                    .extend(registration.employment.matricula.clone());
            }
        }
        let report = calculate_all(&query, periods, dataset)?;
        findings.absorb("report", application::validate(&published, &report)?);
        let bytes = crate::consultation_export::xlsx(
            &query,
            &report,
            crate::consultation_export::Metadata {
                timestamp: chrono::Utc::now().to_rfc3339(),
                employer_kind: Some(spec.employer.kind.clone()),
                employer_number: Some(spec.employer.number.clone()),
                cnpj: None,
                establishments: Vec::new(),
            },
        )?;
        findings.absorb(
            "generated workbook",
            export::validate(&spec, &published, Some(&names), &bytes)?,
        );
        finish(&format!("Publication {name}"), findings)?;
    }
    Ok(())
}

fn compare_worker_evidence(
    source: &Model,
    published: &Model,
    archive: &Archive,
    periods: &[String],
    findings: &mut Findings,
) {
    for (cpf, worker) in &source.workers {
        let actual = published
            .workers
            .get(cpf)
            .map(|found| (&found.events, &found.matriculas));
        let expected = Some((&worker.events, &worker.matriculas));
        if actual != expected {
            let place = format!("Published worker {cpf}");
            findings.equal(&place, &expected, &actual);
            if verbose() {
                for location in archive.worker_context(cpf, periods) {
                    eprintln!("{place} · {location}");
                }
            }
        }
    }
}

/// Runs the same independent validators as the explicit entry points.
#[tokio::test]
#[ignore = "Requires private inputs and a read-only database unless using an export"]
async fn compare_private_reference_workbook() -> Result<()> {
    private_reference_matches_the_source()?;
    if std::env::var_os("ESOCIAL_EXPORTED_XLSX").is_some() {
        private_export_matches_the_source()
    } else {
        verify_publication().await
    }
}

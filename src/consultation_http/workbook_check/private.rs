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

fn finish(stage: &str, findings: Findings) -> Result<()> {
    for difference in findings.differences.iter().take(200) {
        eprintln!("{stage} · {difference}");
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
        let (dataset, _) = repository::snapshot(&pool, &query, &periods)
            .await
            .map_err(|_| anyhow::anyhow!("Cannot read the published consultation"))?;
        let mut published = Model::build(&spec, &dataset.remuneration, &mut findings)?;
        ensure!(
            published.raw == source.raw,
            "Published figures differ from the source"
        );
        for (cpf, worker) in &source.workers {
            let found = published.workers.get(cpf);
            ensure!(
                found
                    .is_some_and(|found| found.events == worker.events
                        && found.matriculas == worker.matriculas),
                "Published workers differ from the source"
            );
        }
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

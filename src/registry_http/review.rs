use super::{repository as repo, Problem, Result};
use crate::auth::{self, Principal};
use module_esocial::{
    registry::{
        Counts, Disposition, Field, Issue, PreviewRow, Review, ReviewEdit, Status, WorkerInput,
    },
    registry_xlsx::{
        normalize_review_identifiers, registration, validate, ParsedRow, Worker, MAX_ROWS,
    },
};
use platform_core::registry::Registration;
use sqlx::{PgConnection, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use uuid::Uuid;

pub struct Plan {
    pub review: Review,
    pub fingerprint: String,
    rows: Vec<(Worker, WorkerInput, repo::ConfirmedFields, Option<i32>)>,
}

pub struct Draft {
    rows: Vec<ParsedRow>,
    original: Arc<BTreeMap<usize, ParsedRow>>,
    hash: String,
    pub company_id: Option<i64>,
    pub legal_name: String,
}

impl Draft {
    pub fn from_workbook(rows: Vec<ParsedRow>, hash: String) -> Self {
        let original = Arc::new(rows.iter().map(|row| (row.row, row.clone())).collect());
        Self {
            rows,
            original,
            hash,
            company_id: None,
            legal_name: String::new(),
        }
    }

    pub fn edit(&self, edit: ReviewEdit) -> Result<Self> {
        if edit.rows.len() > MAX_ROWS {
            return Err(Problem::input(
                "A revisão excede o limite de trabalhadores.",
            ));
        }
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        for (row, mut input) in edit.rows {
            if row == 0 || row > 10_000 || !seen.insert(row) {
                return Err(Problem::input(
                    "A revisão contém números de linha inválidos.",
                ));
            }
            let issues = self
                .original
                .get(&row)
                .into_iter()
                .flat_map(|row| row.issues.iter())
                .filter(|issue| input.get(issue.field).is_empty())
                .cloned()
                .collect();
            normalize_review_identifiers(&mut input);
            rows.push(ParsedRow { row, input, issues });
        }
        Ok(Self {
            rows,
            original: self.original.clone(),
            hash: self.hash.clone(),
            company_id: edit.company_id,
            legal_name: edit.legal_name,
        })
    }
}

pub async fn plan(conn: &mut PgConnection, draft: &Draft) -> Result<Plan> {
    let mut review = Review::default();
    if draft.rows.is_empty() {
        review
            .problems
            .push("Adicione pelo menos um vínculo.".into());
    }

    let mut workers = Vec::with_capacity(draft.rows.len());
    for row in &draft.rows {
        match validate(&row.input) {
            Ok(worker) => workers.push(Some(worker)),
            Err(_) => workers.push(None),
        }
    }
    let mut employers = BTreeSet::new();
    let mut establishments = BTreeSet::new();
    for row in &draft.rows {
        let input = &row.input;
        if let Some(reg) = registration(
            input.get(Field::EmployerKind),
            input.get(Field::EmployerNumber),
            true,
        ) {
            employers.insert((reg.kind, reg.number));
        }
        if let Some(reg) = registration(
            input.get(Field::EstablishmentKind),
            input.get(Field::EstablishmentNumber),
            false,
        ) {
            establishments.insert((reg.kind, reg.number));
        }
    }
    let mut matriculas = BTreeMap::<&str, usize>::new();
    let mut persons = BTreeMap::<&str, (Option<&str>, Option<chrono::NaiveDate>)>::new();
    let mut contradictions = BTreeSet::new();
    for worker in workers.iter().flatten() {
        if let Some(matricula) = worker.matricula.as_deref() {
            *matriculas.entry(matricula).or_default() += 1;
        }
        let (name, birth) = persons.entry(&worker.cpf).or_default();
        if different(*name, worker.name.as_deref()) || different(*birth, worker.birth) {
            contradictions.insert(worker.cpf.as_str());
        }
        *name = name.or(worker.name.as_deref());
        *birth = birth.or(worker.birth);
    }
    review.establishments = establishments
        .iter()
        .map(|(kind, number)| Registration {
            kind: kind.clone(),
            number: number.clone(),
        })
        .collect();
    if employers.len() > 1 {
        review
            .problems
            .push("Confirme uma única inscrição de empregador por importação.".into());
    }

    if employers.len() == 1 {
        let (kind, number) = employers.into_iter().next().unwrap();
        let employer = Registration { kind, number };
        let matched = repo::company_id(conn, &employer).await?;
        review.candidates = if matched.is_none() {
            repo::legacy_candidates(conn, &employer).await?
        } else {
            Vec::new()
        };
        review.company_id = matched.or_else(|| {
            draft.company_id.filter(|candidate| {
                review
                    .candidates
                    .iter()
                    .any(|company| company.id == *candidate)
            })
        });
        if draft.company_id.is_some() && draft.company_id != review.company_id {
            review
                .problems
                .push("A associação da empresa mudou. Revise o empregador.".into());
        }
        if !review.candidates.is_empty() && review.company_id.is_none() {
            review
                .problems
                .push("Escolha qual empresa legada corresponde a este empregador.".into());
        }
        review.legal_name = if let Some(id) = review.company_id {
            repo::companies(conn, "", Some(id), None)
                .await?
                .pop()
                .ok_or(Problem::conflict("Empresa indisponível."))?
                .legal_name
        } else {
            if repo::required_name(&draft.legal_name).is_err() {
                review
                    .problems
                    .push("Informe a razão social da empresa.".into());
            }
            draft.legal_name.trim().to_owned()
        };
        review.employer = Some(employer);
    }

    let mut fingerprints = Vec::with_capacity(draft.rows.len());
    let mut prepared = Vec::new();
    for (row, worker) in draft.rows.iter().zip(workers.iter()) {
        let mut display = PreviewRow {
            row: row.row,
            input: row.input.clone(),
            issues: row.issues.clone(),
            suggested: Status::Undefined,
            disposition: Disposition::New,
        };
        if let Some(worker) = worker {
            display.suggested = worker.suggested;
            if worker
                .matricula
                .as_deref()
                .and_then(|matricula| matriculas.get(matricula))
                .is_some_and(|count| *count > 1)
            {
                add(
                    &mut display,
                    Field::Matricula,
                    "Matrícula repetida nesta importação.",
                );
            }
            if contradictions.contains(worker.cpf.as_str()) {
                add(&mut display, Field::Cpf, "Há informações de identidade incompatíveis para este CPF nas linhas da planilha.");
            }
            let site = match &worker.establishment {
                Some(establishment) => repo::establishment(conn, establishment).await?,
                None => None,
            };
            if site.is_some_and(|(_, owner)| Some(owner) != review.company_id) {
                add(
                    &mut display,
                    Field::EstablishmentNumber,
                    super::IDENTITY_REFERRAL,
                );
            }
            let person = repo::person(conn, &worker.cpf).await?;
            let original = draft.original.get(&row.row).map(|row| &row.input);
            let source_row = original
                .is_some_and(|input| input.get(Field::Matricula).is_empty())
                .then_some(row.row as i32);
            let (relationship, ambiguous) = if let Some(id) = review.company_id {
                repo::workbook_relationship(
                    conn,
                    id,
                    worker.matricula.as_deref(),
                    source_row.map(|row| (draft.hash.as_str(), row)),
                )
                .await?
            } else {
                (None, false)
            };
            if ambiguous {
                add(&mut display, Field::Matricula, "A matrícula indicada e a linha de origem apontam para vínculos diferentes. Nenhum vínculo será unido automaticamente.");
            }
            let mut changes = false;
            if let Some(person) = &person {
                let name = worker.name.is_some() && worker.name != person.name;
                let birth = worker.birth.is_some() && worker.birth != person.birth_date;
                if !row.input.replace_confirmed {
                    if name && person.manually_confirmed && person.name.is_some() {
                        add(&mut display,Field::Name,"O nome diverge do cadastro confirmado. Corrija ou autorize a substituição.");
                    }
                    if birth && person.birth_date.is_some() {
                        add(&mut display,Field::BirthDate,"A data de nascimento diverge do cadastro. Corrija ou autorize a substituição.");
                    }
                }
                changes |= name || birth;
            }
            if let Some(relationship) = &relationship {
                if person.as_ref().map(|person| person.id) != Some(relationship.person_id) {
                    add(
                        &mut display,
                        Field::Matricula,
                        "O vínculo encontrado pertence a outro CPF. Corrija os dados antes de continuar.",
                    );
                }
                let dates_change = (worker.admission.is_some()
                    && worker.admission != relationship.admission)
                    || (worker.termination.is_some()
                        && worker.termination != relationship.termination);
                let next_dates = (
                    worker.admission.or(relationship.admission),
                    worker.termination.or(relationship.termination),
                );
                if matches!(next_dates,(Some(a),Some(t)) if a>t) {
                    add(
                        &mut display,
                        Field::Termination,
                        "As datas propostas são incompatíveis com as datas já cadastradas.",
                    );
                }
                let site_change = worker.establishment.is_some()
                    && relationship.establishment_id != site.map(|(id, _)| id);
                let matricula_change =
                    worker.matricula.is_some() && relationship.matricula != worker.matricula;
                let status_change = row.input.status.is_some_and(|status| {
                    relationship.status.as_deref() != Some(status.key())
                        || relationship.status_source.as_deref() != Some("manual")
                });
                let snapshot = repo::has_observation(worker)
                    && !repo::has_snapshot(conn, relationship.id, &repo::observation_hash(worker))
                        .await?;
                if !row.input.replace_confirmed {
                    if (dates_change || site_change) && relationship.manually_confirmed {
                        add(&mut display,Field::Matricula,"O vínculo foi corrigido manualmente. Revise as datas e o estabelecimento.");
                    }
                    if status_change && relationship.status_source.as_deref() == Some("manual") {
                        add(&mut display,Field::Termination,"A situação foi confirmada manualmente. Revise ou autorize a substituição.");
                    }
                    if snapshot && relationship.observation_source.as_deref() == Some("manual") {
                        add(&mut display,Field::ContractDate,"Há uma observação contratual manual. Autorize a nova observação após revisar os dados.");
                    }
                }
                changes |=
                    dates_change || site_change || matricula_change || status_change || snapshot;
                display.disposition = if changes {
                    Disposition::Updated
                } else {
                    Disposition::Unchanged
                };
            }
            fingerprints.push(repo::digest(&(site, &person, &relationship)));
            let changed =
                |field| original.is_none_or(|original| original.get(field) != row.input.get(field));
            let evidence = repo::ConfirmedFields {
                person: [Field::Cpf, Field::Name, Field::BirthDate]
                    .into_iter()
                    .any(changed),
                relationship: [
                    Field::Matricula,
                    Field::Admission,
                    Field::Termination,
                    Field::EstablishmentKind,
                    Field::EstablishmentNumber,
                ]
                .into_iter()
                .any(changed),
                observation: [
                    Field::Category,
                    Field::TerminationReason,
                    Field::Reinstatement,
                    Field::Job,
                    Field::Occupation,
                    Field::WeeklyHours,
                    Field::Salary,
                    Field::PaymentCode,
                    Field::PaymentUnit,
                    Field::ContractDate,
                    Field::EffectiveDate,
                    Field::TransferDate,
                    Field::RegistrationDate,
                ]
                .into_iter()
                .any(changed),
            };
            prepared.push((worker.clone(), row.input.clone(), evidence, source_row));
        } else if let Err(issues) = validate(&row.input) {
            display.issues.extend(issues);
        }
        if !display.issues.is_empty() {
            display.disposition = Disposition::Conflicting;
        }
        review.counts.record(display.disposition);
        review.rows.push(display);
    }
    review.ready =
        review.employer.is_some() && review.problems.is_empty() && review.counts.conflicting == 0;
    let fingerprint = repo::digest(&(&review, &fingerprints));
    Ok(Plan {
        review,
        fingerprint,
        rows: prepared,
    })
}

fn different<T: PartialEq>(left: Option<T>, right: Option<T>) -> bool {
    matches!((left,right),(Some(l),Some(r)) if l != r)
}
fn add(row: &mut PreviewRow, field: Field, message: &str) {
    row.issues.push(Issue {
        field,
        message: message.into(),
    });
}

pub async fn confirm(
    pool: &PgPool,
    who: &Principal,
    draft: &Draft,
    fingerprint: &str,
    id: Uuid,
    source: &str,
    hash: &str,
) -> Result<Counts> {
    let mut tx = repo::begin_authorized(pool, who).await?;
    let scope = who.scope_tx(&mut tx, "registry.write").await?;
    let create = who.has_global_tx(&mut tx, "companies.create").await?;
    who.global_tx(&mut tx, "people.identity").await?;
    let latest = plan(&mut tx, draft).await?;
    check_scope(&latest.review, &scope, create)?;
    if !latest.review.ready || latest.fingerprint != fingerprint {
        return Err(Problem::conflict(
            "O cadastro mudou após a revisão. Revise a proposta novamente.",
        ));
    }
    let employer = latest
        .review
        .employer
        .as_ref()
        .ok_or(Problem::input("Empregador ausente."))?;
    let company = if let Some(id) = latest.review.company_id {
        id
    } else {
        repo::insert_company(&mut tx, &latest.review.legal_name).await?
    };
    repo::bind_employer(&mut tx, company, employer).await?;
    audit(
        &mut tx,
        id,
        source,
        hash,
        "confirmed",
        &latest.review.counts,
        Some(company),
    )
    .await?;
    repo::apply_rows(&mut tx, company, id, &draft.hash, &latest.rows).await?;
    auth::audit_change(
        &mut tx,
        who,
        "confirm_registry",
        "registry_import",
        Some(id.to_string()),
        Some(company),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(latest.review.counts)
}

pub async fn audit(
    conn: &mut PgConnection,
    id: Uuid,
    source: &str,
    hash: &str,
    outcome: &str,
    counts: &Counts,
    company: Option<i64>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO esocial.registry_imports(id,source_type,file_hash,outcome,counts,company_id)
                 VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(source)
    .bind(hash)
    .bind(outcome)
    .bind(sqlx::types::Json(counts))
    .bind(company)
    .execute(conn)
    .await?;
    Ok(())
}

pub fn check_scope(review: &Review, scope: &[i64], create: bool) -> Result<()> {
    if review.company_id.is_some_and(|id| !scope.contains(&id))
        || review
            .candidates
            .iter()
            .any(|company| !scope.contains(&company.id))
    {
        return Err(Problem::referral());
    }
    if review.company_id.is_none() && review.candidates.is_empty() && !create {
        return Err(auth::Error::Denied.into());
    }
    Ok(())
}

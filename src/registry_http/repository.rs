use crate::auth::{self, Principal};
use chrono::NaiveDate;
use module_esocial::{
    model::Decimal,
    registry::{Field, PersonEdit, Status, WorkerEdit, WorkerInput, WorkerRecord},
    registry_xlsx::{date, registration, validate, Worker},
};
use platform_core::{
    identifier::{identifier_search_key, IdentifierKind},
    registry::{Company, CompanyEdit, Establishment, Person, Registration},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

use super::{Problem, Result};

pub const WRITE_LOCK: i64 = 21120;

pub async fn begin_authorized(
    pool: &PgPool,
    who: &Principal,
) -> Result<Transaction<'static, Postgres>> {
    let mut tx = auth::transaction::begin(pool).await?;
    who.guard(&mut tx, None).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(WRITE_LOCK)
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

#[derive(FromRow)]
struct CompanyRow {
    id: i64,
    legal_name: String,
    kind: Option<String>,
    number: Option<String>,
}

#[derive(FromRow)]
struct SiteRow {
    company_id: i64,
    kind: String,
    number: String,
    label: Option<String>,
}

pub async fn companies(
    conn: &mut PgConnection,
    search: &str,
    id: Option<i64>,
    scope: Option<&[i64]>,
) -> Result<Vec<Company>> {
    companies_page(conn, search, id, scope, 0, 100).await
}

pub(super) async fn companies_page(
    conn: &mut PgConnection,
    search: &str,
    id: Option<i64>,
    scope: Option<&[i64]>,
    offset: i64,
    limit: i64,
) -> Result<Vec<Company>> {
    let rows = sqlx::query_as::<_, CompanyRow>(
        "SELECT c.id,c.legal_name,i.kind,i.number FROM core.companies c
         LEFT JOIN core.company_identifiers i ON i.company_id=c.id
         WHERE ($4::bigint[] IS NULL OR c.id=ANY($4)) AND ($1::bigint IS NULL OR c.id=$1) AND
         ($2='' OR strpos(lower(c.legal_name),lower($2))>0 OR strpos(i.number,$3)>0 OR EXISTS
          (SELECT 1 FROM core.establishments e WHERE e.company_id=c.id AND strpos(e.number,$3)>0))
         ORDER BY c.legal_name,c.id LIMIT $5 OFFSET $6",
    )
    .bind(id)
    .bind(search)
    .bind(identifier_search_key(search))
    .bind(scope)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    let sites = sqlx::query_as::<_, SiteRow>(
        "SELECT company_id,kind,number,label FROM core.establishments WHERE company_id=ANY($1) ORDER BY number")
        .bind(ids).fetch_all(&mut *conn).await?;
    let mut map = BTreeMap::<i64, Vec<Establishment>>::new();
    for site in sites {
        map.entry(site.company_id).or_default().push(Establishment {
            registration: Registration {
                kind: site.kind,
                number: site.number,
            },
            label: site.label,
        });
    }
    Ok(rows
        .into_iter()
        .map(|row| Company {
            id: row.id,
            legal_name: row.legal_name,
            employer: row
                .kind
                .zip(row.number)
                .map(|(kind, number)| Registration { kind, number }),
            establishments: map.remove(&row.id).unwrap_or_default(),
        })
        .collect())
}

pub async fn company_id(conn: &mut PgConnection, employer: &Registration) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT company_id FROM core.company_identifiers WHERE kind=$1 AND number=$2",
    )
    .bind(&employer.kind)
    .bind(&employer.number)
    .fetch_optional(conn)
    .await?)
}

pub async fn legacy_candidates(
    conn: &mut PgConnection,
    employer: &Registration,
) -> Result<Vec<Company>> {
    if employer.kind != "1" {
        return Ok(Vec::new());
    }
    let candidates = sqlx::query_as::<_, (i64,String)>(
        "SELECT company_id,legal_name FROM core.legacy_employer_candidates WHERE number=$1 ORDER BY company_id LIMIT 101")
        .bind(&employer.number).fetch_all(conn).await?;
    if candidates.len() > 100 {
        return Err(Problem::referral());
    }
    Ok(candidates
        .into_iter()
        .map(|(id, legal_name)| Company {
            id,
            legal_name,
            employer: None,
            establishments: Vec::new(),
        })
        .collect())
}

pub async fn bind_employer(
    conn: &mut PgConnection,
    id: i64,
    employer: &Registration,
) -> Result<()> {
    if let Some(current) = company_id(conn, employer).await? {
        return if current == id {
            Ok(())
        } else {
            Err(Problem::referral())
        };
    }
    let previous: Option<String> =
        sqlx::query_scalar("SELECT number FROM core.company_identifiers WHERE company_id=$1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    if previous.is_some() {
        return Err(Problem::conflict(
            "A empresa tem outra inscrição deste tipo.",
        ));
    }
    sqlx::query("INSERT INTO core.company_identifiers(kind,number,company_id) VALUES($1,$2,$3)")
        .bind(&employer.kind)
        .bind(&employer.number)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn insert_company(conn: &mut PgConnection, name: &str) -> Result<i64> {
    let name = required_name(name)?;
    Ok(
        sqlx::query_scalar("INSERT INTO core.companies(legal_name) VALUES($1) RETURNING id")
            .bind(name)
            .fetch_one(conn)
            .await?,
    )
}

pub fn required_name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 300 || value.chars().any(char::is_control) {
        return Err(Problem::input("Informe uma razão social válida."));
    }
    Ok(value)
}

pub async fn establishment(
    conn: &mut PgConnection,
    registration: &Registration,
) -> Result<Option<(i64, i64)>> {
    Ok(
        sqlx::query_as("SELECT id,company_id FROM core.establishments WHERE kind=$1 AND number=$2")
            .bind(&registration.kind)
            .bind(&registration.number)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn ensure_establishment(
    conn: &mut PgConnection,
    id: i64,
    registration: &Registration,
) -> Result<i64> {
    if let Some((site, owner)) = establishment(conn, registration).await? {
        return if owner == id {
            Ok(site)
        } else {
            Err(Problem::referral())
        };
    }
    Ok(sqlx::query_scalar(
        "INSERT INTO core.establishments(company_id,kind,number) VALUES($1,$2,$3) RETURNING id",
    )
    .bind(id)
    .bind(&registration.kind)
    .bind(&registration.number)
    .fetch_one(conn)
    .await?)
}

pub async fn save_company(pool: &PgPool, who: &Principal, edit: CompanyEdit) -> Result<Company> {
    let mut tx = begin_authorized(pool, who).await?;
    match edit.id {
        Some(id) => who.company_tx(&mut tx, "registry.write", id).await?,
        None => who.global_tx(&mut tx, "companies.create").await?,
    }
    let id = match edit.id {
        Some(id) => {
            let updated = sqlx::query("UPDATE core.companies SET legal_name=$2 WHERE id=$1")
                .bind(id)
                .bind(required_name(&edit.legal_name)?)
                .execute(&mut *tx)
                .await?;
            if updated.rows_affected() != 1 {
                return Err(Problem::missing("Empresa não encontrada."));
            }
            id
        }
        None => insert_company(&mut tx, &edit.legal_name).await?,
    };
    if let Some(reg) = edit.employer {
        let reg = registration(&reg.kind, &reg.number, true)
            .ok_or(Problem::input("Inscrição do empregador inválida."))?;
        let candidates = legacy_candidates(&mut tx, &reg).await?;
        if !candidates.is_empty() && !candidates.iter().any(|candidate| candidate.id == id) {
            return Err(Problem::referral());
        }
        bind_employer(&mut tx, id, &reg).await?;
    } else if edit.id.is_none() {
        return Err(Problem::input("Informe a inscrição do empregador."));
    }
    if let Some(site) = edit.establishment {
        let reg = registration(&site.registration.kind, &site.registration.number, false)
            .ok_or(Problem::input("Inscrição do estabelecimento inválida."))?;
        let label = site
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if label.is_some_and(|s| s.len() > 300 || s.chars().any(char::is_control)) {
            return Err(Problem::input("Nome do estabelecimento inválido."));
        }
        let site_id = ensure_establishment(&mut tx, id, &reg).await?;
        sqlx::query("UPDATE core.establishments SET label=$2 WHERE id=$1")
            .bind(site_id)
            .bind(label)
            .execute(&mut *tx)
            .await?;
    }
    let company = companies(&mut tx, "", Some(id), None)
        .await?
        .pop()
        .ok_or(Problem::missing("Empresa não encontrada."))?;
    auth::audit_change(
        &mut tx,
        who,
        "save_company",
        "company",
        Some(id.to_string()),
        Some(id),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(company)
}

#[derive(Clone, FromRow, Serialize)]
pub struct PersonRow {
    pub id: i64,
    pub cpf: String,
    pub name: Option<String>,
    pub birth_date: Option<NaiveDate>,
    pub manually_confirmed: bool,
}

#[derive(Clone, FromRow, Serialize)]
pub struct Relationship {
    pub id: i64,
    pub person_id: i64,
    pub establishment_id: Option<i64>,
    pub matricula: Option<String>,
    pub admission: Option<NaiveDate>,
    pub termination: Option<NaiveDate>,
    pub manually_confirmed: bool,
    pub status: Option<String>,
    pub status_source: Option<String>,
    pub observation: Option<String>,
    pub observation_source: Option<String>,
}

const RELATIONSHIP_SQL: &str =
    "SELECT r.id,r.person_id,r.establishment_id,r.matricula,r.admission,r.termination,r.manually_confirmed,
      s.status,s.source AS status_source,o.source_hash AS observation,o.source AS observation_source
     FROM esocial.employment_relationships r
     LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id
     LEFT JOIN esocial.current_contract_observation o ON o.relationship_id=r.id ";

pub async fn person(conn: &mut PgConnection, cpf: &str) -> Result<Option<PersonRow>> {
    Ok(sqlx::query_as(
        "SELECT id,cpf,name,birth_date,manually_confirmed FROM core.people WHERE cpf=$1",
    )
    .bind(cpf)
    .fetch_optional(conn)
    .await?)
}

pub async fn relationship(
    conn: &mut PgConnection,
    company: i64,
    matricula: Option<&str>,
) -> Result<Option<Relationship>> {
    let Some(matricula) = matricula else {
        return Ok(None);
    };
    Ok(sqlx::query_as(&format!(
        "{RELATIONSHIP_SQL} WHERE r.company_id=$1 AND r.matricula=$2"
    ))
    .bind(company)
    .bind(matricula)
    .fetch_optional(conn)
    .await?)
}

pub async fn workbook_relationship(
    conn: &mut PgConnection,
    company: i64,
    matricula: Option<&str>,
    origin: Option<(&str, i32)>,
) -> Result<(Option<Relationship>, bool)> {
    let Some((hash, row)) = origin else {
        return relationship(conn, company, matricula)
            .await
            .map(|record| (record, false));
    };
    let mut matches = sqlx::query_as::<_, Relationship>(&format!(
        "{RELATIONSHIP_SQL} WHERE r.company_id=$1 AND (r.matricula=$2 OR
         r.id=(SELECT relationship_id FROM esocial.employment_relationship_workbook_rows
               WHERE company_id=$1 AND workbook_sha256=$3 AND workbook_row=$4))"
    ))
    .bind(company)
    .bind(matricula)
    .bind(hash)
    .bind(row)
    .fetch_all(conn)
    .await?;
    let ambiguous = matches.len() > 1 || matches.first().is_some_and(|record| {
        matches!((matricula, record.matricula.as_deref()), (Some(proposed), Some(current)) if proposed != current)
    });
    Ok((matches.pop(), ambiguous))
}

async fn optional_site(
    conn: &mut PgConnection,
    company: i64,
    worker: &Worker,
) -> Result<Option<i64>> {
    match &worker.establishment {
        Some(site) => ensure_establishment(conn, company, site).await.map(Some),
        None => Ok(None),
    }
}

#[derive(FromRow)]
struct WorkerRow {
    id: i64,
    company_id: i64,
    company_name: String,
    person_id: i64,
    cpf: String,
    name: Option<String>,
    birth_date: Option<NaiveDate>,
    matricula: Option<String>,
    admission: Option<NaiveDate>,
    termination: Option<NaiveDate>,
    employer_kind: Option<String>,
    employer_number: Option<String>,
    establishment_kind: Option<String>,
    establishment_number: Option<String>,
    status: Option<String>,
    salary: Option<Decimal>,
    weekly_hours: Option<Decimal>,
    details: Option<sqlx::types::Json<BTreeMap<Field, String>>>,
}

pub async fn workers(
    conn: &mut PgConnection,
    search: &str,
    company: Option<i64>,
    status: Option<Status>,
    id: Option<i64>,
    scope: Option<&[i64]>,
) -> Result<Vec<WorkerRecord>> {
    let rows = sqlx::query_as::<_, WorkerRow>(
        "SELECT r.id,c.id AS company_id,c.legal_name AS company_name,p.id AS person_id,p.cpf,p.name,p.birth_date,
          r.matricula,r.admission,r.termination,i.kind AS employer_kind,i.number AS employer_number,
          e.kind AS establishment_kind,e.number AS establishment_number,s.status,o.salary,o.weekly_hours,o.details
         FROM esocial.employment_relationships r JOIN core.people p ON p.id=r.person_id JOIN core.companies c ON c.id=r.company_id
         LEFT JOIN core.company_identifiers i ON i.company_id=c.id LEFT JOIN core.establishments e ON e.id=r.establishment_id
         LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id
         LEFT JOIN esocial.current_contract_observation o ON o.relationship_id=r.id
         WHERE ($1::bigint IS NULL OR c.id=$1) AND ($2::text IS NULL OR coalesce(s.status,'undefined')=$2)
           AND ($3='' OR strpos(lower(p.name),lower($3))>0 OR strpos(p.cpf,$5)>0 OR strpos(lower(r.matricula),lower($3))>0)
           AND ($4::bigint IS NULL OR r.id=$4) AND ($6::bigint[] IS NULL OR c.id=ANY($6))
         ORDER BY p.name NULLS LAST,p.cpf,c.legal_name,r.matricula LIMIT 100")
        .bind(company).bind(status.map(Status::key)).bind(search).bind(id).bind(identifier_search_key(search)).bind(scope).fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let birth_date = row.birth_date.map(|value| value.to_string());
            let mut fields = row.details.map_or_else(BTreeMap::new, |details| details.0);
            for (field, value) in [
                (Field::Cpf, Some(row.cpf.clone())),
                (Field::Name, row.name.clone()),
                (Field::BirthDate, birth_date.clone()),
                (Field::Matricula, row.matricula),
                (Field::Admission, row.admission.map(|v| v.to_string())),
                (Field::Termination, row.termination.map(|v| v.to_string())),
                (Field::EmployerKind, row.employer_kind),
                (Field::EmployerNumber, row.employer_number),
                (Field::EstablishmentKind, row.establishment_kind),
                (Field::EstablishmentNumber, row.establishment_number),
                (Field::Salary, row.salary.map(|v| v.to_string())),
                (Field::WeeklyHours, row.weekly_hours.map(|v| v.to_string())),
            ] {
                if let Some(value) = value {
                    fields.insert(field, value);
                }
            }
            WorkerRecord {
                id: row.id,
                company_id: row.company_id,
                company_name: row.company_name,
                person: Person {
                    id: row.person_id,
                    cpf: row.cpf,
                    name: row.name,
                    birth_date,
                },
                input: WorkerInput {
                    fields,
                    status: row.status.as_deref().and_then(Status::from_key),
                    replace_confirmed: false,
                },
            }
        })
        .collect())
}

pub fn digest(value: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("serializable registry value"))
    )
}
pub fn observation_hash(worker: &Worker) -> String {
    digest(&(
        &worker.details,
        worker.observed,
        worker.effective,
        worker.salary,
        worker.hours,
    ))
}
pub fn has_observation(worker: &Worker) -> bool {
    !worker.details.is_empty() || worker.salary.is_some() || worker.hours.is_some()
}
pub async fn has_snapshot(
    conn: &mut PgConnection,
    relationship: i64,
    digest: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM esocial.contract_observations WHERE relationship_id=$1 AND source_hash=$2)")
        .bind(relationship).bind(digest).fetch_one(conn).await?)
}

#[derive(Clone, Copy, Default)]
pub struct ConfirmedFields {
    pub person: bool,
    pub relationship: bool,
    pub observation: bool,
}

struct Change<'a> {
    company: i64,
    site: Option<i64>,
    person: Option<i64>,
    relationship: Option<i64>,
    worker: &'a Worker,
    status: Option<Status>,
    import: Option<Uuid>,
    evidence: ConfirmedFields,
    edit_identity: bool,
}

async fn write_worker(conn: &mut PgConnection, change: Change<'_>) -> Result<i64> {
    let Change {
        company,
        site,
        person,
        relationship,
        worker,
        status,
        import,
        evidence,
        edit_identity,
    } = change;
    let manual = import.is_none();
    let identity_confirmed = manual || evidence.person;
    let relationship_confirmed = manual || evidence.relationship;
    let person_id = if let Some(id) = person {
        if !edit_identity {
            // The company relationship may change independently of shared person identity.
        } else if manual && relationship.is_some() {
            sqlx::query(
                "UPDATE core.people SET cpf=$2,name=$3,birth_date=$4,manually_confirmed=true,
                   cadastral_name_event=NULL,cadastral_birth_event=NULL WHERE id=$1",
            )
            .bind(id)
            .bind(&worker.cpf)
            .bind(&worker.name)
            .bind(worker.birth)
            .execute(&mut *conn)
            .await?;
        } else {
            sqlx::query(
                "UPDATE core.people SET name=coalesce($2,name),birth_date=coalesce($3,birth_date),
                         cadastral_name_event=CASE WHEN $4 OR ($2 IS NOT NULL AND name IS DISTINCT FROM $2) THEN NULL ELSE cadastral_name_event END,
                         cadastral_birth_event=CASE WHEN $4 OR ($3 IS NOT NULL AND birth_date IS DISTINCT FROM $3) THEN NULL ELSE cadastral_birth_event END,
                         manually_confirmed=manually_confirmed OR $4 WHERE id=$1 AND
                         (name,birth_date,manually_confirmed) IS DISTINCT FROM
                         (coalesce($2,name),coalesce($3,birth_date),manually_confirmed OR $4)",
            )
            .bind(id)
            .bind(&worker.name)
            .bind(worker.birth)
            .bind(identity_confirmed)
            .execute(&mut *conn)
            .await?;
        }
        id
    } else {
        sqlx::query_scalar("INSERT INTO core.people(cpf,name,birth_date,manually_confirmed) VALUES($1,$2,$3,$4) RETURNING id")
            .bind(&worker.cpf).bind(&worker.name).bind(worker.birth).bind(identity_confirmed).fetch_one(&mut *conn).await?
    };
    let relationship_id = if let Some(id) = relationship {
        sqlx::query("UPDATE esocial.employment_relationships SET
            establishment_id=CASE WHEN $6 THEN $2 ELSE coalesce($2,establishment_id) END,
            matricula=CASE WHEN $6 THEN $3 ELSE coalesce($3,matricula) END,
            admission=CASE WHEN $6 THEN $4 ELSE coalesce($4,admission) END,
            termination=CASE WHEN $6 THEN $5 ELSE coalesce($5,termination) END,
            cadastral_admission_event=CASE WHEN $7 OR ($4 IS NOT NULL AND admission IS DISTINCT FROM $4) THEN NULL ELSE cadastral_admission_event END,
            cadastral_termination_event=CASE WHEN $7 OR ($5 IS NOT NULL AND termination IS DISTINCT FROM $5) THEN NULL ELSE cadastral_termination_event END,
            manually_confirmed=manually_confirmed OR $7,
            cadastral_inactive=CASE WHEN $7 THEN false ELSE cadastral_inactive END WHERE id=$1 AND
            (($7 AND cadastral_inactive) OR
            (establishment_id,matricula,admission,termination,manually_confirmed) IS DISTINCT FROM
            (CASE WHEN $6 THEN $2 ELSE coalesce($2,establishment_id) END,
             CASE WHEN $6 THEN $3 ELSE coalesce($3,matricula) END,
             CASE WHEN $6 THEN $4 ELSE coalesce($4,admission) END,
                   CASE WHEN $6 THEN $5 ELSE coalesce($5,termination) END,manually_confirmed OR $7))")
            .bind(id).bind(site).bind(&worker.matricula).bind(worker.admission).bind(worker.termination)
            .bind(manual).bind(relationship_confirmed).execute(&mut *conn).await?;
        id
    } else {
        sqlx::query_scalar(
            "INSERT INTO esocial.employment_relationships
          (company_id,person_id,establishment_id,matricula,admission,termination,manually_confirmed)
          VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING id",
        )
        .bind(company)
        .bind(person_id)
        .bind(site)
        .bind(&worker.matricula)
        .bind(worker.admission)
        .bind(worker.termination)
        .bind(relationship_confirmed)
        .fetch_one(&mut *conn)
        .await?
    };
    if let Some(status) = status.or_else(|| relationship.is_none().then_some(Status::Undefined)) {
        let explicit = change.status.is_some() || manual;
        let source = if explicit { "manual" } else { "registry" };
        let effective = if status == Status::Terminated {
            worker.termination
        } else {
            None
        };
        sqlx::query("INSERT INTO esocial.employment_status_history(relationship_id,status,effective_on,source,import_id)
         SELECT $1,$2,$3,$4,$5 WHERE (SELECT status FROM esocial.current_employment_status WHERE relationship_id=$1)
         IS DISTINCT FROM $2 OR ($4='manual' AND (SELECT source FROM esocial.current_employment_status WHERE relationship_id=$1) IS DISTINCT FROM $4)")
            .bind(relationship_id).bind(status.key()).bind(effective).bind(source).bind(import).execute(&mut *conn).await?;
    }
    if has_observation(worker) {
        sqlx::query("INSERT INTO esocial.contract_observations
          (relationship_id,observed_on,effective_on,salary,weekly_hours,details,source_hash,source,import_id)
          VALUES($1,coalesce($2,CURRENT_DATE),$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(relationship_id,source_hash) DO NOTHING")
            .bind(relationship_id).bind(worker.observed).bind(worker.effective).bind(worker.salary).bind(worker.hours)
            .bind(sqlx::types::Json(&worker.details)).bind(observation_hash(worker))
            .bind(if manual || evidence.observation { "manual" } else { "registry" }).bind(import).execute(conn).await?;
    }
    Ok(relationship_id)
}

pub async fn apply_rows(
    conn: &mut PgConnection,
    id: i64,
    import: Uuid,
    hash: &str,
    rows: &[(Worker, WorkerInput, ConfirmedFields, Option<i32>)],
) -> Result<()> {
    for (worker, input, evidence, row) in rows {
        let site = optional_site(conn, id, worker).await?;
        let person = person(conn, &worker.cpf).await?.map(|p| p.id);
        let origin = row.map(|row| (hash, row));
        let (existing, ambiguous) =
            workbook_relationship(conn, id, worker.matricula.as_deref(), origin).await?;
        if ambiguous
            || existing
                .as_ref()
                .is_some_and(|r| Some(r.person_id) != person)
        {
            return Err(Problem::conflict(
                "A matrícula pertence a outro trabalhador.",
            ));
        }
        let relationship_id = write_worker(
            conn,
            Change {
                company: id,
                site,
                person,
                relationship: existing.map(|r| r.id),
                worker,
                status: input.status,
                import: Some(import),
                evidence: *evidence,
                edit_identity: true,
            },
        )
        .await?;
        if let Some((hash, row)) = origin {
            sqlx::query(
                "INSERT INTO esocial.employment_relationship_workbook_rows
                 (company_id,workbook_sha256,workbook_row,relationship_id)
                 VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(hash)
            .bind(row)
            .bind(relationship_id)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

pub async fn save_worker(pool: &PgPool, who: &Principal, edit: WorkerEdit) -> Result<WorkerRecord> {
    let worker = validate(&edit.input).map_err(|issues| {
        Problem::input_owned(
            issues
                .into_iter()
                .map(|issue| format!("{} — {}", issue.field.label(), issue.message))
                .collect::<Vec<_>>()
                .join(" "),
        )
    })?;
    let mut tx = begin_authorized(pool, who).await?;
    who.company_tx(&mut tx, "registry.write", edit.company_id)
        .await?;
    let edit_identity = who.has_global_tx(&mut tx, "people.identity").await?;
    if company_id(&mut tx, &worker.employer).await? != Some(edit.company_id) {
        return Err(Problem::input(
            "Selecione uma empresa com inscrição correspondente.",
        ));
    }
    let site = optional_site(&mut tx, edit.company_id, &worker).await?;
    let registered_person = person(&mut tx, &worker.cpf).await?;
    if !edit_identity && edit.relationship_id.is_none() {
        if let Some(person) = &registered_person {
            let linked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM esocial.employment_relationships
                WHERE person_id=$1 AND company_id=$2)",
            )
            .bind(person.id)
            .bind(edit.company_id)
            .fetch_one(&mut *tx)
            .await?;
            if !linked {
                return Err(Problem::referral());
            }
        }
    }
    if edit.relationship_id.is_none()
        && registered_person.as_ref().is_some_and(|record| {
            matches!((&record.name, &worker.name), (Some(a), Some(b)) if a != b)
                || matches!((record.birth_date, worker.birth), (Some(a), Some(b)) if a != b)
        })
    {
        return Err(Problem::conflict("O CPF já está cadastrado com outros dados. Corrija a pessoa no vínculo existente antes de adicionar outro."));
    }
    let existing_person = registered_person.as_ref().map(|person| person.id);
    let person = if let Some(id) = edit.relationship_id {
        let owner: Option<(i64, Option<String>)> = sqlx::query_as(
            "SELECT person_id,matricula FROM esocial.employment_relationships WHERE id=$1 AND company_id=$2",
        )
        .bind(id)
        .bind(edit.company_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (owner, current_matricula) =
            owner.ok_or(Problem::missing("Vínculo não encontrado."))?;
        if current_matricula.is_some() && worker.matricula.is_none() {
            return Err(Problem::input(
                "Informe a matrícula para este vínculo já identificado.",
            ));
        }
        if existing_person.is_some_and(|p| p != owner) {
            return Err(Problem::referral());
        }
        if !edit_identity && existing_person != Some(owner) {
            return Err(Problem::referral());
        }
        Some(owner)
    } else {
        existing_person
    };
    if let Some(existing) =
        relationship(&mut tx, edit.company_id, worker.matricula.as_deref()).await?
    {
        if edit.relationship_id != Some(existing.id) {
            return Err(Problem::conflict("A empresa já possui esta matrícula."));
        }
    }
    let id = write_worker(
        &mut tx,
        Change {
            company: edit.company_id,
            site,
            person,
            relationship: edit.relationship_id,
            worker: &worker,
            status: edit.input.status,
            import: None,
            evidence: ConfirmedFields::default(),
            edit_identity,
        },
    )
    .await?;
    let record = workers(&mut tx, "", None, None, Some(id), None)
        .await?
        .pop()
        .ok_or(Problem::missing("Vínculo não encontrado."))?;
    auth::audit_change(
        &mut tx,
        who,
        "save_relationship",
        "relationship",
        Some(id.to_string()),
        Some(edit.company_id),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(record)
}

pub async fn unlinked_people(conn: &mut PgConnection, search: &str) -> Result<Vec<Person>> {
    let rows = sqlx::query_as::<_, PersonRow>(
        "SELECT id,cpf,name,birth_date,manually_confirmed FROM core.people p
         WHERE NOT EXISTS (SELECT 1 FROM esocial.employment_relationships r WHERE r.person_id=p.id)
           AND ($1='' OR strpos(lower(p.name),lower($1))>0 OR strpos(p.cpf,$2)>0)
         ORDER BY p.name NULLS LAST,p.cpf LIMIT 100",
    )
    .bind(search)
    .bind(identifier_search_key(search))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(person_record).collect())
}

fn person_record(row: PersonRow) -> Person {
    Person {
        id: row.id,
        cpf: row.cpf,
        name: row.name,
        birth_date: row.birth_date.map(|value| value.to_string()),
    }
}

pub async fn save_person(pool: &PgPool, who: &Principal, edit: PersonEdit) -> Result<Person> {
    let cpf = IdentifierKind::Cpf
        .normalize(&edit.cpf)
        .ok_or(Problem::input("Informe um CPF válido."))?;
    let name = edit
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    if name.is_some_and(|name| name.len() > 300 || name.chars().any(char::is_control)) {
        return Err(Problem::input(
            "Informe um nome válido de até 300 caracteres.",
        ));
    }
    let birth = edit
        .birth_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| date(value).ok_or(Problem::input("Informe uma data de nascimento válida.")))
        .transpose()?;
    let mut tx = begin_authorized(pool, who).await?;
    who.global_tx(&mut tx, "people.identity").await?;
    let row = if let Some(id) = edit.id {
        sqlx::query_as::<_, PersonRow>(
            "UPDATE core.people SET name=$3,birth_date=$4,manually_confirmed=true,
             cadastral_name_event=NULL,cadastral_birth_event=NULL WHERE id=$1 AND cpf=$2
             RETURNING id,cpf,name,birth_date,manually_confirmed",
        )
        .bind(id)
        .bind(&cpf)
        .bind(name)
        .bind(birth)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Problem::missing("Pessoa não encontrada para este CPF."))?
    } else {
        if person(&mut tx, &cpf).await?.is_some() {
            return Err(Problem::conflict(
                "Este CPF já está cadastrado. Consulte o registro existente.",
            ));
        }
        sqlx::query_as::<_, PersonRow>(
            "INSERT INTO core.people(cpf,name,birth_date,manually_confirmed) VALUES($1,$2,$3,true)
             RETURNING id,cpf,name,birth_date,manually_confirmed",
        )
        .bind(&cpf)
        .bind(name)
        .bind(birth)
        .fetch_one(&mut *tx)
        .await?
    };
    auth::audit_change(
        &mut tx,
        who,
        "save_person",
        "person",
        Some(row.id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(person_record(row))
}

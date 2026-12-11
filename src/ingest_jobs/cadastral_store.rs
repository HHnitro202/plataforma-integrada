//! Transactional publication from a receipt-reconciled stream into the shared registry.
mod absences;

use anyhow::{ensure, Result};
use chrono::NaiveDate;
use module_esocial::{
    business::{Decision, Kind},
    cadastral::{self, EventType, Evidence},
    import_model::CadastralSummary,
    model::Decimal,
    registry::Field,
};
use sqlx::{types::Json, FromRow, PgConnection, Postgres, QueryBuilder};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const MAX_EVENTS: usize = 30_000;

#[derive(FromRow)]
struct Fact {
    xml_hash: String,
    evidence: Json<Evidence>,
    company_id: Option<i64>,
    state: String,
    reason: Option<String>,
}

impl Fact {
    fn effective(&self) -> bool {
        self.state == "effective"
    }

    fn provisional_name(&self) -> bool {
        self.state == "pending"
            && self.reason.as_deref() == Some("missing_target_receipt")
            && self.evidence.event == EventType::PersonalChange
            && self.evidence.header.kind != Kind::Exclusion
            && self.evidence.header.retification.as_deref() == Some("2")
    }
}

type Issues<'a> = BTreeSet<(&'a str, &'static str)>;

pub(super) async fn publish(conn: &mut PgConnection, import: Uuid) -> Result<CadastralSummary> {
    let found: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT xml_hash) FROM esocial.archive_import_documents
         WHERE import_id=$1 AND cadastral IS NOT NULL",
    )
    .bind(import)
    .fetch_one(&mut *conn)
    .await?;
    if found == 0 {
        return Ok(CadastralSummary::default());
    }
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(crate::registry_http::REGISTRY_WRITE_LOCK)
        .execute(&mut *conn)
        .await?;
    let new = sqlx::query(
        "INSERT INTO esocial.cadastral_events(xml_hash,first_import_id,evidence)
         SELECT DISTINCT ON (xml_hash) xml_hash,$1,cadastral FROM esocial.archive_import_documents
         WHERE import_id=$1 AND cadastral IS NOT NULL ORDER BY xml_hash,ordinal
         ON CONFLICT DO NOTHING",
    )
    .bind(import)
    .execute(&mut *conn)
    .await?
    .rows_affected();

    let events: Vec<(Json<Evidence>, Option<i64>)> = sqlx::query_as(
        "WITH scoped AS (
           SELECT DISTINCT e.employer_kind,e.employer_number,e.environment,
             (e.evidence->>'event'='absence') AS absence
           FROM esocial.cadastral_events e JOIN esocial.archive_import_documents d USING(xml_hash)
           WHERE d.import_id=$1 AND d.cadastral IS NOT NULL AND e.employer_kind IS NOT NULL
         )
         SELECT e.evidence,c.company_id FROM esocial.cadastral_events e
         LEFT JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
         WHERE EXISTS (SELECT FROM scoped s WHERE
             (s.employer_kind,s.employer_number,s.environment)=(e.employer_kind,e.employer_number,e.environment)
             AND (NOT s.absence OR e.evidence->>'event'='absence'))
         OR (e.employer_kind IS NULL AND EXISTS (SELECT FROM esocial.archive_import_documents d
             WHERE d.import_id=$1 AND d.xml_hash=e.xml_hash AND d.cadastral IS NOT NULL))
         LIMIT $2",
    ).bind(import).bind(MAX_EVENTS as i64 + 1).fetch_all(&mut *conn).await?;
    ensure!(events.len() <= MAX_EVENTS, "cadastral_reconciliation_limit");
    let (evidence, companies): (Vec<_>, Vec<_>) = events
        .into_iter()
        .map(|(event, company)| (event.0, company))
        .unzip();
    let decisions = cadastral::reconcile(&evidence);
    save_decisions(conn, &decisions).await?;
    let by_hash: BTreeMap<_, _> = decisions.iter().map(|d| (d.xml_hash.as_str(), d)).collect();
    let scope_hashes = evidence
        .iter()
        .map(|e| e.header.xml_hash.as_str())
        .collect::<Vec<_>>();
    let initial_cpfs: Vec<_> = evidence
        .iter()
        .filter(|event| event.event != EventType::Absence)
        .filter(|event| {
            event
                .header
                .authority
                .as_ref()
                .is_some_and(|auth| auth.environment == "1")
        })
        .filter_map(|event| event.header.cpf.as_deref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    sqlx::query(
        "DELETE FROM esocial.cadastral_issues i USING esocial.cadastral_events e
         WHERE i.xml_hash=e.xml_hash AND (i.xml_hash=ANY($1) OR (left(i.code,7)='person_' AND e.cpf=ANY($2)))",
    ).bind(&scope_hashes).bind(&initial_cpfs).execute(&mut *conn).await?;
    let mut issues = Issues::new();
    let mut relationships = BTreeMap::<(i64, &str), Vec<&Evidence>>::new();
    for (event, company) in evidence.iter().zip(companies.iter().copied()) {
        if event.event == EventType::Absence {
            continue;
        }
        let Some(authority) = event.header.authority.as_ref() else {
            continue;
        };
        if authority.environment != "1" {
            continue;
        }
        let decision = by_hash[event.header.xml_hash.as_str()];
        if company.is_none() && matches!(decision.state, "effective" | "pending") {
            issues.insert((&event.header.xml_hash, "company_unresolved"));
        }
        if event.header.kind != Kind::Exclusion {
            if let (Some(company), Some(matricula)) = (company, event.matricula.as_deref()) {
                relationships
                    .entry((company, matricula))
                    .or_default()
                    .push(event);
            }
        }
    }

    // CPF is shared across companies. Recompute from all registered production
    // employers that have evidence for an affected person.
    let people = sqlx::query_as::<_, Fact>(
        "SELECT e.xml_hash,e.evidence,c.company_id,d.state,d.reason FROM esocial.cadastral_events e
         JOIN esocial.cadastral_decisions d USING(xml_hash)
         JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
         WHERE e.environment='1' AND e.cpf=ANY($1) AND e.evidence->>'event'<>'absence'
         AND (d.state='effective' OR (d.state='pending' AND d.reason='missing_target_receipt'))
         ORDER BY e.xml_hash LIMIT $2",
    )
    .bind(&initial_cpfs)
    .bind(MAX_EVENTS as i64 + 1)
    .fetch_all(&mut *conn)
    .await?;
    ensure!(people.len() <= MAX_EVENTS, "cadastral_reconciliation_limit");
    let mut personal = BTreeMap::<_, Vec<_>>::new();
    for fact in &people {
        if let Some(cpf) = fact.evidence.header.cpf.as_deref() {
            personal.entry(cpf).or_default().push(fact);
        }
    }
    for cpf in initial_cpfs {
        project_person(
            conn,
            cpf,
            personal.get(cpf).map_or(&[], Vec::as_slice),
            &mut issues,
        )
        .await?;
    }
    for ((company, matricula), events) in relationships {
        project_relationship(conn, company, matricula, &events, &by_hash, &mut issues).await?;
    }
    absences::project(conn, &evidence, &companies, &by_hash, &mut issues).await?;
    save_issues(conn, &issues).await?;
    let (effective,pending): (i64,i64)=sqlx::query_as(
        "WITH own AS (SELECT DISTINCT xml_hash FROM esocial.archive_import_documents WHERE import_id=$1 AND cadastral IS NOT NULL)
         SELECT count(*) FILTER (WHERE d.state='effective'
                    AND NOT EXISTS (SELECT FROM esocial.cadastral_issues i WHERE i.xml_hash=d.xml_hash AND left(i.code,8)='absence_')),
                count(*) FILTER (WHERE d.state IN ('pending','conflict')
                    OR EXISTS (SELECT FROM esocial.cadastral_issues i WHERE i.xml_hash=d.xml_hash))
         FROM own JOIN esocial.cadastral_decisions d USING(xml_hash)",
    ).bind(import).fetch_one(conn).await?;
    Ok(CadastralSummary {
        found: found as usize,
        new,
        effective: effective as usize,
        pending: pending as usize,
    })
}

async fn save_decisions(conn: &mut PgConnection, decisions: &[Decision]) -> Result<()> {
    for batch in decisions.chunks(256) {
        let mut sql = QueryBuilder::<Postgres>::new(
            "INSERT INTO esocial.cadastral_decisions (xml_hash,state,reason,related_hash) ",
        );
        sql.push_values(batch, |mut row, decision| {
            row.push_bind(&decision.xml_hash)
                .push_bind(decision.state)
                .push_bind(decision.reason)
                .push_bind(&decision.related_hash);
        });
        sql.push(" ON CONFLICT(xml_hash) DO UPDATE SET state=excluded.state,reason=excluded.reason,related_hash=excluded.related_hash
            WHERE (cadastral_decisions.state,cadastral_decisions.reason,cadastral_decisions.related_hash)
                IS DISTINCT FROM (excluded.state,excluded.reason,excluded.related_hash)");
        sql.build().execute(&mut *conn).await?;
    }
    Ok(())
}

async fn save_issues(conn: &mut PgConnection, issues: &Issues<'_>) -> Result<()> {
    let records: Vec<_> = issues.iter().collect();
    for batch in records.chunks(256) {
        let mut sql =
            QueryBuilder::<Postgres>::new("INSERT INTO esocial.cadastral_issues (xml_hash,code) ");
        sql.push_values(batch, |mut row, &(hash, code)| {
            row.push_bind(hash).push_bind(code);
        });
        sql.push(" ON CONFLICT DO NOTHING")
            .build()
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

#[derive(FromRow)]
struct Person {
    name: Option<String>,
    birth_date: Option<NaiveDate>,
    manually_confirmed: bool,
    cadastral_name_event: Option<String>,
    cadastral_birth_event: Option<String>,
}

fn adopt<'a, T: Clone + PartialEq>(
    prior: Option<T>,
    source: Option<String>,
    confirmed: bool,
    candidate: Option<(T, &'a str)>,
    issue: &'static str,
    issues: &mut Issues<'a>,
) -> (Option<T>, Option<String>) {
    if confirmed || (prior.is_some() && source.is_none()) {
        if let Some((value, hash)) = candidate {
            if prior.as_ref() != Some(&value) && (prior.is_some() || confirmed) {
                issues.insert((hash, issue));
            }
        }
        return (prior, source);
    }
    match candidate {
        Some((value, hash)) => (Some(value), Some(hash.into())),
        None => (None, None),
    }
}

async fn project_person<'a>(
    conn: &mut PgConnection,
    cpf: &str,
    facts: &[&'a Fact],
    issues: &mut Issues<'a>,
) -> Result<()> {
    for fact in facts {
        if (fact.effective() || fact.provisional_name())
            && matches!(
                fact.evidence.event,
                EventType::Admission | EventType::PersonalChange
            )
            && fact.evidence.name.is_none()
        {
            issues.insert((&fact.xml_hash, "person_missing_name"));
        }
    }
    let dated_name = |f: &Fact| {
        f.evidence
            .name
            .as_ref()
            .zip(f.evidence.effective_on)
            .is_some()
    };
    let confirmed = facts
        .iter()
        .copied()
        .filter(|f| f.effective() && dated_name(f))
        .collect::<Vec<_>>();
    let names = if confirmed.is_empty() {
        facts
            .iter()
            .copied()
            .filter(|f| f.provisional_name() && dated_name(f))
            .collect::<Vec<_>>()
    } else {
        confirmed
    };
    let latest = names.iter().filter_map(|f| f.evidence.effective_on).max();
    let most_recent: Vec<_> = names
        .into_iter()
        .filter(|f| f.evidence.effective_on == latest)
        .collect();
    let name = match most_recent.first() {
        Some(first)
            if most_recent
                .iter()
                .all(|f| f.evidence.name == first.evidence.name) =>
        {
            first
                .evidence
                .name
                .clone()
                .map(|value| (value, first.xml_hash.as_str()))
        }
        _ => {
            issues.extend(
                most_recent
                    .iter()
                    .map(|f| (f.xml_hash.as_str(), "person_conflicting_names")),
            );
            None
        }
    };
    let births: Vec<_> = facts
        .iter()
        .filter(|f| f.effective())
        .filter_map(|f| f.evidence.birth.map(|date| (date, f.xml_hash.as_str())))
        .collect();
    let birth = match births.first().copied() {
        Some(first) if births.iter().all(|(date, _)| *date == first.0) => Some(first),
        _ => {
            issues.extend(
                births
                    .into_iter()
                    .map(|(_, hash)| (hash, "person_conflicting_birth_dates")),
            );
            None
        }
    };
    let enrollment = facts.iter().any(|f| {
        f.effective() && f.evidence.event == EventType::Admission && f.company_id.is_some()
    });
    let prior=sqlx::query_as::<_,Person>(
        "SELECT name,birth_date,manually_confirmed,cadastral_name_event,cadastral_birth_event FROM core.people WHERE cpf=$1",
    ).bind(cpf).fetch_optional(&mut *conn).await?;
    if let Some(prior) = prior {
        let (name, name_source) = adopt(
            prior.name,
            prior.cadastral_name_event,
            prior.manually_confirmed,
            name,
            "person_registry_name_conflict",
            issues,
        );
        let (birth, birth_source) = adopt(
            prior.birth_date,
            prior.cadastral_birth_event,
            prior.manually_confirmed,
            birth,
            "person_registry_birth_conflict",
            issues,
        );
        sqlx::query(
            "UPDATE core.people SET name=$2,birth_date=$3,cadastral_name_event=$4,cadastral_birth_event=$5 WHERE cpf=$1
             AND (name,birth_date,cadastral_name_event,cadastral_birth_event) IS DISTINCT FROM ($2,$3,$4,$5)"
        ).bind(cpf).bind(name).bind(birth).bind(name_source).bind(birth_source).execute(conn).await?;
    } else if enrollment || name.is_some() || birth.is_some() {
        let (name, name_source) = name.unzip();
        let (birth, birth_source) = birth.unzip();
        sqlx::query("INSERT INTO core.people(cpf,name,birth_date,cadastral_name_event,cadastral_birth_event) VALUES ($1,$2,$3,$4,$5)")
            .bind(cpf).bind(name).bind(birth).bind(name_source).bind(birth_source).execute(conn).await?;
    }
    Ok(())
}

#[derive(FromRow)]
struct Relationship {
    id: i64,
    cpf: String,
    admission: Option<NaiveDate>,
    termination: Option<NaiveDate>,
    manually_confirmed: bool,
    cadastral_created: bool,
    cadastral_admission_event: Option<String>,
    cadastral_termination_event: Option<String>,
}

async fn project_relationship<'a>(
    conn: &mut PgConnection,
    company: i64,
    matricula: &str,
    events: &[&'a Evidence],
    decisions: &BTreeMap<&str, &Decision>,
    issues: &mut Issues<'a>,
) -> Result<()> {
    let active = events
        .iter()
        .copied()
        .filter(|e| decisions[e.header.xml_hash.as_str()].state == "effective")
        .collect::<Vec<_>>();
    let admissions = active
        .iter()
        .copied()
        .filter(|e| e.event == EventType::Admission)
        .collect::<Vec<_>>();
    let unique = if admissions.len() == 1 {
        admissions.first().copied()
    } else {
        None
    };
    if admissions.len() > 1 {
        issues.extend(
            admissions
                .iter()
                .map(|e| (e.header.xml_hash.as_str(), "relationship_ambiguous")),
        );
    }
    let prior = sqlx::query_as::<_, Relationship>(
        "SELECT r.id,p.cpf,r.admission,r.termination,r.manually_confirmed,r.cadastral_created,
          r.cadastral_admission_event,r.cadastral_termination_event
         FROM esocial.employment_relationships r JOIN core.people p ON r.person_id=p.id
         WHERE r.company_id=$1 AND r.matricula=$2",
    )
    .bind(company)
    .bind(matricula)
    .fetch_optional(&mut *conn)
    .await?;
    let admission_fact = unique.filter(|event| {
        let agrees = prior
            .as_ref()
            .is_none_or(|record| event.header.cpf.as_deref() == Some(record.cpf.as_str()));
        if !agrees {
            issues.insert((&event.header.xml_hash, "relationship_conflict"));
        }
        agrees
    });
    let id = if let Some(prior) = prior.as_ref() {
        prior.id
    } else if let Some(event) = admission_fact {
        sqlx::query_scalar(
            "INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,cadastral_created)
             SELECT $1,id,$2,true FROM core.people WHERE cpf=$3 RETURNING id",
        ).bind(company).bind(matricula).bind(event.header.cpf.as_deref()).fetch_one(&mut *conn).await?
    } else {
        issues.extend(
            active
                .iter()
                .filter(|event| event.event != EventType::Admission)
                .map(|e| (e.header.xml_hash.as_str(), "relationship_missing")),
        );
        return Ok(());
    };
    let cpf = prior
        .as_ref()
        .map(|p| p.cpf.as_str())
        .or_else(|| admission_fact.and_then(|e| e.header.cpf.as_deref()))
        .unwrap();
    let confirmed = prior.as_ref().is_some_and(|p| p.manually_confirmed);
    let inactive = prior.as_ref().is_some_and(|p| p.cadastral_created)
        && !confirmed
        && admission_fact.is_none();
    let eligible: Vec<_> = active
        .into_iter()
        .filter(|event| {
            if event.header.cpf.as_deref() != Some(cpf) {
                issues.insert((&event.header.xml_hash, "relationship_conflict"));
                false
            } else if inactive || (admissions.len() > 1 && !confirmed) {
                issues.insert((&event.header.xml_hash, "relationship_ambiguous"));
                false
            } else {
                true
            }
        })
        .collect();

    let start = admission_fact.and_then(|e| {
        e.effective_on
            .map(|date| (date, e.header.xml_hash.as_str()))
    });
    let old_start = prior.as_ref().and_then(|p| p.admission);
    let old_end = prior.as_ref().and_then(|p| p.termination);
    let old_start_hash = prior
        .as_ref()
        .and_then(|p| p.cadastral_admission_event.clone());
    let old_end_hash = prior
        .as_ref()
        .and_then(|p| p.cadastral_termination_event.clone());
    let (mut admission, mut admission_hash) = adopt(
        old_start,
        old_start_hash.clone(),
        confirmed,
        start,
        "relationship_admission_conflict",
        issues,
    );
    // Never write a changed admission date past a protected termination date.
    if old_end
        .zip(admission)
        .is_some_and(|(end, start)| end < start)
        && (confirmed || old_end_hash.is_none())
    {
        if let Some((_, hash)) = start {
            issues.insert((hash, "event_outside_relationship"));
        }
        (admission, admission_hash) = (old_start, old_start_hash);
    }
    let endings: Vec<_> = eligible
        .iter()
        .filter_map(|event| {
            let date = event.termination?;
            if admission.is_none() || admission.is_some_and(|start| date < start) {
                issues.insert((&event.header.xml_hash, "event_outside_relationship"));
                return None;
            }
            Some((date, event))
        })
        .collect();
    let end = endings
        .first()
        .copied()
        .filter(|(first, _)| endings.iter().all(|(date, _)| date == first));
    if end.is_none() {
        issues.extend(endings.iter().map(|(_, event)| {
            (
                event.header.xml_hash.as_str(),
                "relationship_competing_terminations",
            )
        }));
    }
    let (termination, termination_hash) = adopt(
        old_end,
        old_end_hash,
        confirmed,
        end.map(|(date, event)| (date, event.header.xml_hash.as_str())),
        "relationship_termination_conflict",
        issues,
    );
    sqlx::query(
        "UPDATE esocial.employment_relationships SET admission=$2,termination=$3,cadastral_admission_event=$4,
         cadastral_termination_event=$5,cadastral_inactive=$6 WHERE id=$1
         AND (admission,termination,cadastral_admission_event,cadastral_termination_event,cadastral_inactive)
             IS DISTINCT FROM ($2,$3,$4,$5,$6)",
    ).bind(id).bind(admission).bind(termination).bind(admission_hash).bind(termination_hash).bind(inactive)
        .execute(&mut *conn).await?;
    if inactive {
        return Ok(());
    }
    if let Some(event) = admission_fact.filter(|event| event.effective_on == admission) {
        status(conn, id, event, "active", event.effective_on).await?;
    }
    if let Some((date, event)) = end.filter(|(date, _)| Some(*date) == termination) {
        status(conn, id, event, "terminated", Some(date)).await?;
    }
    for event in eligible
        .into_iter()
        .filter(|e| matches!(e.event, EventType::Admission | EventType::ContractChange))
    {
        let Some(date) = event.effective_on else {
            continue;
        };
        if admission.is_none_or(|start| date < start) || termination.is_some_and(|end| date > end) {
            issues.insert((&event.header.xml_hash, "event_outside_relationship"));
            continue;
        }
        observe(conn, id, event, issues).await?;
    }
    Ok(())
}

async fn status(
    conn: &mut PgConnection,
    id: i64,
    event: &Evidence,
    status: &str,
    date: Option<NaiveDate>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO esocial.employment_status_history(relationship_id,status,source,observed_on,effective_on,cadastral_event_hash)
         VALUES($1,$2,'esocial',$3,$4,$5) ON CONFLICT(relationship_id,cadastral_event_hash,status) DO NOTHING",
    ).bind(id).bind(status).bind(event.observed_on).bind(date).bind(&event.header.xml_hash).execute(conn).await?;
    Ok(())
}

async fn observe<'a>(
    conn: &mut PgConnection,
    id: i64,
    event: &'a Evidence,
    issues: &mut Issues<'a>,
) -> Result<()> {
    let contract = &event.contract;
    let fields: BTreeMap<Field, String> = [
        (Field::Job, contract.job_title.as_ref()),
        (Field::Occupation, contract.occupation.as_ref()),
        (Field::Category, contract.category.as_ref()),
        (Field::PaymentCode, contract.salary_unit.as_ref()),
    ]
    .into_iter()
    .filter_map(|(field, value)| value.map(|value| (field, value.clone())))
    .collect();
    if fields.is_empty() && contract.salary.is_none() && contract.weekly_hours.is_none() {
        return Ok(());
    }
    let manual:Option<(Option<Decimal>,Option<Decimal>,Json<BTreeMap<Field,String>>)>=sqlx::query_as(
        "SELECT salary,weekly_hours,details FROM esocial.contract_observations WHERE relationship_id=$1 AND source='manual'
         ORDER BY coalesce(effective_on,observed_on) DESC,id DESC LIMIT 1",
    ).bind(id).fetch_optional(&mut *conn).await?;
    if manual.is_some_and(|(salary, hours, details)| {
        salary.zip(contract.salary).is_some_and(|(a, b)| a != b)
            || hours
                .zip(contract.weekly_hours)
                .is_some_and(|(a, b)| a != b)
            || fields
                .iter()
                .any(|(field, value)| details.get(field).is_some_and(|prior| prior != value))
    }) {
        issues.insert((&event.header.xml_hash, "contract_registry_conflict"));
    }
    sqlx::query(
        "INSERT INTO esocial.contract_observations(relationship_id,observed_on,effective_on,salary,weekly_hours,details,source_hash,source,cadastral_event_hash)
         VALUES($1,$2,$3,$4,$5,$6,$7,'esocial',$7) ON CONFLICT(relationship_id,source_hash) DO NOTHING",
    ).bind(id).bind(event.observed_on).bind(event.effective_on).bind(contract.salary).bind(contract.weekly_hours)
      .bind(Json(fields)).bind(&event.header.xml_hash).execute(conn).await?;
    Ok(())
}

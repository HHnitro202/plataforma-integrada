use super::Problem;
use module_esocial::{consultation::*, model::Decimal, registry::Status};
use sqlx::{FromRow, PgConnection, PgPool};

type Result<T> = std::result::Result<T, Problem>;

pub(super) async fn companies(pool: &PgPool, scope: &[i64]) -> Result<Vec<CompanyOption>> {
    let rows = sqlx::query_as::<_, (i64, String)>(
        "SELECT id,legal_name FROM core.companies WHERE id=ANY($1) ORDER BY legal_name,id LIMIT 10001",
    )
    .bind(scope)
    .fetch_all(pool)
    .await?;
    if rows.len() > 10000 {
        return Err(Problem::too_large());
    }
    Ok(rows
        .into_iter()
        .map(|(id, name)| CompanyOption { id, name })
        .collect())
}

async fn company(conn: &mut PgConnection, id: i64) -> Result<CompanyOption> {
    let name = sqlx::query_scalar("SELECT legal_name FROM core.companies WHERE id=$1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(Problem::missing)?;
    Ok(CompanyOption { id, name })
}

pub(super) async fn competences(pool: &PgPool, id: i64) -> Result<Vec<String>> {
    let mut connection = pool.acquire().await?;
    company(&mut connection, id).await?;
    effective_competences(&mut connection, id, None, None).await
}

async fn effective_competences(
    conn: &mut PgConnection,
    id: i64,
    first: Option<&str>,
    last: Option<&str>,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT e.competence FROM esocial.effective_remuneration_events e
        WHERE e.company_id=$1 AND e.assessment='1'
        AND e.competence BETWEEN coalesce($2,'0001-01') AND coalesce($3,'9999-12')
        AND EXISTS (SELECT 1 FROM esocial.remuneration_items i
          WHERE i.xml_hash=e.xml_hash AND i.period_kind='monthly' AND i.period=e.competence)
        ORDER BY e.competence",
    )
    .bind(id)
    .bind(first)
    .bind(last)
    .fetch_all(conn)
    .await?)
}

#[derive(FromRow)]
struct Registered {
    cpf: String,
    name: Option<String>,
    id: i64,
    matricula: Option<String>,
    admission: Option<String>,
    termination: Option<String>,
    status: String,
}

#[derive(FromRow)]
struct Item {
    cpf: String,
    name: Option<String>,
    relationship_id: Option<i64>,
    source_group: Option<String>,
    matricula: Option<String>,
    period: String,
    code: String,
    rubric_table: String,
    quantity: Option<Decimal>,
    amount: Decimal,
    missing_quantity: bool,
    nature_groups: sqlx::types::Json<Vec<Vec<String>>>,
}

#[derive(Default)]
pub(super) struct WorkerDetailData {
    pub sources: Vec<Source>,
    pub more_sources: bool,
    pub original_items: Vec<OriginalItem>,
}

pub(super) struct CompanyRegistration {
    pub employer_kind: Option<String>,
    pub employer_number: Option<String>,
    pub cnpj: Option<String>,
    pub establishments: Vec<String>,
}

pub(super) async fn snapshot(
    pool: &PgPool,
    query: &Query,
    periods: &[String],
) -> Result<(Dataset, WorkerDetailData)> {
    let (input, detail, _) = reporting_snapshot(pool, query, periods, false).await?;
    Ok((input, detail))
}

pub(super) async fn export_snapshot(
    pool: &PgPool,
    query: &Query,
    periods: &[String],
) -> Result<(Dataset, CompanyRegistration)> {
    let (input, _, registration) = reporting_snapshot(pool, query, periods, true).await?;
    Ok((input, registration.ok_or_else(Problem::missing)?))
}

async fn reporting_snapshot(
    pool: &PgPool,
    query: &Query,
    periods: &[String],
    for_export: bool,
) -> Result<(Dataset, WorkerDetailData, Option<CompanyRegistration>)> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='15s'")
        .execute(&mut *tx)
        .await?;
    let company = company(&mut tx, query.company_id).await?;
    let registration = if for_export {
        let (employer_kind, employer_number, cnpj, establishments): (
            Option<String>,
            Option<String>,
            Option<String>,
            Vec<String>,
        ) = sqlx::query_as(
            "SELECT i.kind,i.number,c.tax_id,ARRAY(
                 SELECT number FROM core.establishments e WHERE e.company_id=c.id AND e.kind='1'
                 ORDER BY number LIMIT 1001
             ) FROM core.companies c
                LEFT JOIN core.company_identifiers i ON i.company_id=c.id WHERE c.id=$1",
        )
        .bind(query.company_id)
        .fetch_one(&mut *tx)
        .await?;
        Some(CompanyRegistration {
            employer_kind,
            employer_number,
            cnpj,
            establishments,
        })
    } else {
        None
    };
    let company_periods = effective_competences(
        &mut tx,
        query.company_id,
        Some(&query.first),
        Some(&query.last),
    )
    .await?;
    let registrations = sqlx::query_as::<_, Registered>(
        "SELECT p.cpf,p.name,r.id,r.matricula,r.admission::text,r.termination::text,
             coalesce(s.status,'undefined') AS status
         FROM esocial.employment_relationships r JOIN core.people p ON p.id=r.person_id
         LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id
         WHERE NOT r.cadastral_inactive AND r.company_id=$1 AND ($2='' OR strpos(p.cpf,$2)>0)
         AND ($3='' OR strpos(lower(p.name),$3)>0) AND ($4='' OR strpos(lower(r.matricula),$4)>0)
         ORDER BY r.id LIMIT 10001",
    )
    .bind(query.company_id)
    .bind(&query.cpf)
    .bind(&query.name)
    .bind(&query.matricula)
    .fetch_all(&mut *tx)
    .await?;
    if registrations.len() > 10000 {
        return Err(Problem::too_large());
    }
    let eligible: Option<Vec<i64>> = query.status.map(|status| {
        registrations
            .iter()
            .filter(|r| r.status == status.key())
            .map(|r| r.id)
            .collect()
    });
    let items = sqlx::query_as::<_, Item>(
        "SELECT e.cpf,p.name,e.relationship_id,e.matricula,e.period,e.code,e.rubric_table,
         CASE WHEN e.matricula IS NULL AND e.relationship_id IS NULL THEN e.xml_hash||':'||e.declaration_group END AS source_group,
         sum(e.quantity) AS quantity,sum(e.amount) AS amount,bool_or(e.quantity IS NULL) AS missing_quantity,
         jsonb_agg(DISTINCT e.natures) AS nature_groups
         FROM esocial.effective_remuneration e LEFT JOIN core.people p ON p.id=e.person_id
         WHERE e.company_id=$1 AND e.assessment='1' AND e.period_kind='monthly'
         AND e.competence BETWEEN $2 AND $3 AND e.period BETWEEN $2 AND $3
         AND ($4='' OR strpos(e.cpf,$4)>0) AND ($5='' OR strpos(lower(p.name),$5)>0)
         AND ($6='' OR strpos(lower(e.matricula),$6)>0)
         AND ($7::bigint[] IS NULL OR e.relationship_id=ANY($7))
         GROUP BY e.cpf,p.name,e.relationship_id,e.matricula,e.period,e.code,e.rubric_table,source_group
         LIMIT $8",
    ).bind(query.company_id).bind(&query.first).bind(&query.last).bind(&query.cpf)
        .bind(&query.name).bind(&query.matricula).bind(&eligible).bind(MAX_ITEMS + 1)
        .fetch_all(&mut *tx).await?;
    if items.len() as i64 > MAX_ITEMS {
        return Err(Problem::too_large());
    }
    let (rules, catalogs) = if query.reference_profile {
        (Vec::new(), Vec::new())
    } else {
        reporting_rules(&mut tx, query, periods).await?
    };
    let pending: Vec<(Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT DISTINCT e.cpf,p.name,coalesce(e.competence,'')
         FROM core.company_identifiers c JOIN esocial.remuneration_events e
           ON e.employer_kind=c.kind AND e.employer_number=c.number
         JOIN esocial.remuneration_decisions d ON d.xml_hash=e.xml_hash
         LEFT JOIN core.people p ON p.cpf=e.cpf
         WHERE c.company_id=$1 AND e.environment='1' AND d.state IN ('pending','conflict')
         AND (e.assessment='1' OR (e.kind='exclusion' AND e.assessment IS NULL))
         AND (e.competence BETWEEN $2 AND $3 OR (e.kind='exclusion' AND e.competence IS NULL))
         LIMIT 10001",
    )
    .bind(query.company_id)
    .bind(&query.first)
    .bind(&query.last)
    .fetch_all(&mut *tx)
    .await?;
    if pending.len() > 10000 {
        return Err(Problem::too_large());
    }
    let detail = worker_detail(&mut tx, query, &eligible).await?;
    tx.commit().await?;
    Ok((
        Dataset {
            company,
            company_periods,
            catalogs,
            registrations: registrations
                .into_iter()
                .map(|row| Registration {
                    cpf: row.cpf,
                    name: row.name,
                    employment: Employment {
                        id: row.id,
                        matricula: row.matricula,
                        admission: row.admission,
                        termination: row.termination,
                        status: Status::from_key(&row.status).unwrap_or_default(),
                    },
                })
                .collect(),
            remuneration: items
                .into_iter()
                .map(|row| Remuneration {
                    cpf: row.cpf,
                    name: row.name,
                    relationship: row.relationship_id,
                    source_group: row.source_group,
                    matricula: row.matricula,
                    period: row.period,
                    code: row.code,
                    table: row.rubric_table,
                    quantity: row.quantity,
                    amount: row.amount,
                    missing_quantity: row.missing_quantity,
                    nature_missing: row.nature_groups.iter().any(Vec::is_empty),
                    natures: row.nature_groups.0.into_iter().flatten().collect(),
                })
                .collect(),
            rules,
            pending: pending
                .into_iter()
                .map(|(cpf, name, period)| Pending { cpf, name, period })
                .collect(),
        },
        detail,
        registration,
    ))
}

#[derive(FromRow)]
struct RuleRow {
    code: String,
    table: String,
    first: String,
    last: Option<String>,
    description: String,
    include_value: Option<bool>,
    count_hours: Option<bool>,
    company_exception: bool,
    nature: Option<String>,
}

#[derive(FromRow)]
struct AssignedMonth {
    period: String,
    ordinal: i64,
    catalog_id: i64,
    catalog: String,
    source: String,
    profile_id: Option<i64>,
    profile: Option<String>,
}

pub(crate) async fn reporting_rules(
    conn: &mut PgConnection,
    query: &Query,
    periods: &[String],
) -> Result<(Vec<Rule>, Vec<AppliedCatalog>)> {
    let valid: bool = sqlx::query_scalar("SELECT
       ($1::bigint IS NULL OR EXISTS (SELECT FROM core.rubric_catalogs WHERE id=$1 AND active))
       AND ($2::bigint IS NULL OR EXISTS (SELECT FROM esocial.calculation_profiles WHERE id=$2 AND active))")
        .bind(query.catalog_id).bind(query.profile_id).fetch_one(&mut *conn).await?;
    if !valid {
        return Err(Problem::input(
            "Selecione um catálogo e um perfil disponíveis.",
        ));
    }
    let assignments = sqlx::query_as::<_, AssignedMonth>(
       r#"SELECT m.period,m.ordinal,c.id AS catalog_id,c.name AS catalog,c.source,p.id AS profile_id,p.name AS profile
          FROM unnest($2::text[]) WITH ORDINALITY m(period,ordinal)
          LEFT JOIN LATERAL (
             SELECT a.catalog_id,a.profile_id FROM esocial.company_catalogs a
              WHERE a.company_id=$1 AND m.period BETWEEN a."first" AND coalesce(a."last",'9999-12')
              ORDER BY a."first" DESC LIMIT 1
          ) a ON true
          JOIN core.rubric_catalogs c ON c.id=coalesce($3,a.catalog_id) AND c.active
          LEFT JOIN esocial.calculation_profiles p ON p.id=coalesce($4,a.profile_id) AND p.active
          ORDER BY m.ordinal"#)
        .bind(query.company_id).bind(periods).bind(query.catalog_id).bind(query.profile_id)
        .fetch_all(&mut *conn).await?;
    let mut rows = sqlx::query_as::<_, RuleRow>(
       r#"SELECT code,rubric_table AS "table",effective_from AS "first",effective_until AS "last",
            description,include_value,count_hours,true AS company_exception,NULL::text AS nature
          FROM esocial.overtime_reporting_rules
          WHERE company_id=$1 AND effective_from<=$2 AND (effective_until IS NULL OR effective_until >= $3)
          LIMIT 5001"#).bind(query.company_id).bind(&query.last).bind(&query.first).fetch_all(&mut *conn).await?;
    if rows.len() > 5000 {
        return Err(Problem::too_large());
    }
    if !assignments.is_empty() {
        let months: Vec<_> = assignments.iter().map(|m| m.period.as_str()).collect();
        let catalogs: Vec<_> = assignments.iter().map(|m| m.catalog_id).collect();
        let profiles: Vec<_> = assignments.iter().map(|m| m.profile_id).collect();
        rows.extend(sqlx::query_as::<_, RuleRow>(
            r#"SELECT d.code,d."table",m.period AS "first",m.period AS "last",d.description,
                     r.include_value,r.count_hours,false AS company_exception,d.nature
               FROM unnest($1::text[],$2::bigint[],$3::bigint[]) m(period,catalog,profile)
               JOIN core.rubric_definitions d ON d.catalog_id=m.catalog AND d.active
                 AND m.period BETWEEN d."first" AND coalesce(d."last",'9999-12')
               LEFT JOIN esocial.calculation_profile_rules r ON r.definition_id=d.id AND r.profile_id=m.profile
               LIMIT 30001"#).bind(months).bind(catalogs).bind(profiles)
            .fetch_all(conn).await?);
    }
    if rows.len() > 30000 {
        return Err(Problem::too_large());
    }
    let mut names = Vec::<AppliedCatalog>::new();
    let mut previous = 0;
    for assignment in assignments {
        match names.last_mut() {
            Some(last)
                if assignment.ordinal == previous + 1
                    && last.catalog_id == assignment.catalog_id
                    && last.profile_id == assignment.profile_id =>
            {
                last.last = assignment.period;
            }
            _ => names.push(AppliedCatalog {
                catalog_id: assignment.catalog_id,
                catalog: assignment.catalog,
                source: assignment.source,
                profile_id: assignment.profile_id,
                profile: assignment.profile,
                first: assignment.period.clone(),
                last: assignment.period,
            }),
        }
        previous = assignment.ordinal;
    }
    Ok((
        rows.into_iter()
            .map(|row| Rule {
                key: RubricKey {
                    code: row.code,
                    table: (!row.table.is_empty()).then_some(row.table),
                },
                first: row.first,
                last: row.last,
                description: row.description,
                include_value: row.include_value,
                count_hours: row.count_hours,
                company_exception: row.company_exception,
                nature: row.nature,
            })
            .collect(),
        names,
    ))
}

#[derive(FromRow)]
struct OriginalRow {
    xml_hash: String,
    competence: String,
    period: String,
    matricula: Option<String>,
    code: String,
    rubric_table: String,
    quantity: Option<Decimal>,
    amount: Decimal,
    factor: Option<Decimal>,
    natures: sqlx::types::Json<Vec<String>>,
}

async fn worker_detail(
    conn: &mut PgConnection,
    query: &Query,
    eligible: &Option<Vec<i64>>,
) -> Result<WorkerDetailData> {
    let Some(worker) = &query.worker else {
        return Ok(WorkerDetailData::default());
    };
    let (id, matricula, unresolved, source_group) = match &worker.contract {
        Some(ContractKey::Registered(id)) => (Some(*id), None, false, None),
        Some(ContractKey::Unregistered(matricula)) => (None, matricula.as_deref(), true, None),
        Some(ContractKey::SourceGroup(group)) => (None, None, true, Some(group.as_str())),
        None => (None, None, false, None),
    };
    let originals = sqlx::query_as::<_, OriginalRow>(
        "SELECT e.xml_hash,e.competence,e.period,e.matricula,e.code,e.rubric_table,
            e.quantity,e.amount,e.factor,e.natures
         FROM esocial.effective_remuneration e LEFT JOIN core.people p ON p.id=e.person_id
         WHERE e.company_id=$1 AND e.assessment='1' AND e.period_kind='monthly'
          AND e.competence BETWEEN $2 AND $3 AND e.period BETWEEN $2 AND $3 AND e.cpf=$4
          AND ($5::bigint IS NULL OR e.relationship_id=$5)
          AND (NOT $6 OR (e.relationship_id IS NULL AND e.matricula IS NOT DISTINCT FROM $7))
          AND ($8='' OR strpos(lower(e.matricula),$8)>0)
          AND ($9::bigint[] IS NULL OR e.relationship_id=ANY($9))
          AND ($10::text IS NULL OR (e.xml_hash||':'||e.declaration_group)=$10)
          AND ($11='' OR strpos(lower(p.name),$11)>0)
          ORDER BY e.period,e.xml_hash,e.ordinal LIMIT $12",
    )
    .bind(query.company_id)
    .bind(&query.first)
    .bind(&query.last)
    .bind(&worker.cpf)
    .bind(id)
    .bind(unresolved)
    .bind(matricula)
    .bind(&query.matricula)
    .bind(eligible)
    .bind(source_group)
    .bind(&query.name)
    .bind(MAX_ITEMS + 1)
    .fetch_all(&mut *conn)
    .await?;
    if originals.len() as i64 > MAX_ITEMS {
        return Err(Problem::too_large());
    }

    let events: std::collections::BTreeSet<_> = originals
        .iter()
        .map(|row| (row.competence.as_str(), row.xml_hash.as_str()))
        .collect();
    let more_sources = events.len() > 100;
    let hashes: Vec<_> = events.into_iter().take(100).map(|(_, hash)| hash).collect();
    let rows: Vec<(Option<String>, Option<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT e.header->>'event_id',e.header->>'receipt',e.competence,source.import_id::text
         FROM esocial.remuneration_events e
         LEFT JOIN LATERAL (SELECT import_id FROM esocial.finalized_event_sources f
            WHERE f.xml_hash=e.xml_hash ORDER BY import_id LIMIT 1) source ON true
         WHERE e.xml_hash=ANY($1::text[]) ORDER BY e.competence,e.xml_hash",
    )
    .bind(hashes)
    .fetch_all(conn)
    .await?;
    Ok(WorkerDetailData {
        sources: rows
            .into_iter()
            .map(|(event_id, receipt, period, import_id)| Source {
                event_id,
                receipt,
                period,
                import_id,
            })
            .collect(),
        more_sources,
        original_items: originals
            .into_iter()
            .map(|row| OriginalItem {
                period: row.period,
                rubric: RubricKey {
                    code: row.code,
                    table: Some(row.rubric_table),
                },
                matricula: row.matricula,
                quantity: row.quantity,
                amount: row.amount,
                factor: row.factor,
                natures: row.natures.0,
            })
            .collect(),
    })
}

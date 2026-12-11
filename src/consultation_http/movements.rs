//! Shared read of published monthly movements. The caller chooses the period and identity policy.
use super::Problem;
use module_esocial::{
    consultation::{Query, Remuneration, MAX_ITEMS},
    model::Decimal,
};
use sqlx::{types::Json, FromRow, PgConnection};

pub(crate) enum Scope<'a> {
    Historical {
        query: &'a Query,
        eligible: Option<&'a [i64]>,
    },
    ByRelationship(&'a [i64]),
}

pub(crate) struct Movement {
    pub remuneration: Remuneration,
    pub value_movement: bool,
    pub quantity_movement: bool,
    pub source_signature: Option<String>,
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
    value_movement: bool,
    quantity_movement: bool,
    nature_groups: Json<Vec<Vec<String>>>,
    source_signature: Option<String>,
}

pub(crate) async fn load(
    conn: &mut PgConnection,
    company: i64,
    first: &str,
    last: &str,
    scope: Scope<'_>,
) -> Result<Vec<Movement>, Problem> {
    let (cpf, name, matricula, relationships, by_relationship) = match scope {
        Scope::Historical { query, eligible } => (
            query.cpf.as_str(),
            query.name.as_str(),
            query.matricula.as_str(),
            eligible,
            false,
        ),
        Scope::ByRelationship(ids) => ("", "", "", Some(ids), true),
    };
    let rows = sqlx::query_as::<_, Item>(
        "SELECT CASE WHEN $8 THEN '' ELSE e.cpf END AS cpf,
         CASE WHEN NOT $8 THEN p.name END AS name, e.relationship_id,
         CASE WHEN NOT $8 THEN e.matricula END AS matricula, e.period,e.code,e.rubric_table,
         CASE WHEN NOT $8 AND e.matricula IS NULL AND e.relationship_id IS NULL
           THEN e.xml_hash||':'||e.declaration_group END AS source_group,
         sum(e.quantity) AS quantity,sum(e.amount) AS amount,bool_or(e.quantity IS NULL) AS missing_quantity,
         bool_or(e.amount<>0) AS value_movement,coalesce(bool_or(e.quantity<>0),false) AS quantity_movement,
         jsonb_agg(DISTINCT e.natures) AS nature_groups,
         CASE WHEN $8 THEN encode(sha256(convert_to(string_agg(e.xml_hash||':'||e.ordinal, ','
           ORDER BY e.xml_hash,e.ordinal), 'UTF8')), 'hex') END AS source_signature
         FROM esocial.effective_remuneration e LEFT JOIN core.people p ON p.id=e.person_id
         WHERE e.company_id=$1 AND e.assessment='1' AND e.period_kind='monthly'
         AND e.competence BETWEEN $2 AND $3 AND e.period BETWEEN $2 AND $3
         AND ($4='' OR strpos(e.cpf,$4)>0) AND ($5='' OR strpos(lower(p.name),$5)>0)
         AND ($6='' OR strpos(lower(e.matricula),$6)>0)
         AND ($7::bigint[] IS NULL OR e.relationship_id=ANY($7))
         AND (NOT $8 OR (e.environment='1' AND e.period=e.competence))
         GROUP BY 1,2,3,4,5,6,7,8 LIMIT $9",
    ).bind(company).bind(first).bind(last).bind(cpf).bind(name).bind(matricula)
        .bind(relationships).bind(by_relationship).bind(MAX_ITEMS + 1)
        .fetch_all(conn).await?;
    if rows.len() as i64 > MAX_ITEMS {
        return Err(Problem::too_large());
    }
    Ok(rows
        .into_iter()
        .map(|row| Movement {
            value_movement: row.value_movement,
            quantity_movement: row.quantity_movement,
            source_signature: row.source_signature,
            remuneration: Remuneration {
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
            },
        })
        .collect())
}

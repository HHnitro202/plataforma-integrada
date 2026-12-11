use super::Problem;
use module_esocial::consultation::{
    AppliedCatalog, AppliedMonth, RubricKey, Rule, RuleProvenance, RuleSelection,
};
use sqlx::{FromRow, PgConnection};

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
    definition_id: Option<i64>,
    definition_revision: Option<i32>,
    valid_first: String,
    valid_last: Option<String>,
}

#[derive(FromRow)]
struct AssignedMonth {
    period: String,
    ordinal: i64,
    catalog_id: Option<i64>,
    catalog: Option<String>,
    source: Option<String>,
    profile_id: Option<i64>,
    profile: Option<String>,
    assignment_first: Option<String>,
    assignment_last: Option<String>,
}

pub(crate) struct Configuration {
    pub rules: Vec<Rule>,
    assignments: Vec<AssignedMonth>,
    selection: RuleSelection,
}

impl Configuration {
    pub(crate) fn months(&self) -> Vec<AppliedMonth> {
        let uses_assignment =
            self.selection.catalog_id.is_none() || self.selection.profile_id.is_none();
        self.assignments
            .iter()
            .map(|row| AppliedMonth {
                competencia: row.period.clone(),
                catalogo_id: row.catalog_id,
                catalogo: row.catalog.clone(),
                perfil_id: row.profile_id,
                perfil: row.profile.clone(),
                catalogo_explicito: self.selection.catalog_id.is_some(),
                perfil_explicito: self.selection.profile_id.is_some(),
                atribuicao_inicio: uses_assignment
                    .then(|| row.assignment_first.clone())
                    .flatten(),
                atribuicao_fim: uses_assignment
                    .then(|| row.assignment_last.clone())
                    .flatten(),
            })
            .collect()
    }

    pub(super) fn historical_catalogs(&self) -> Vec<AppliedCatalog> {
        let mut names = Vec::<AppliedCatalog>::new();
        let mut previous = 0;
        for assignment in &self.assignments {
            let (Some(catalog_id), Some(catalog), Some(source)) = (
                assignment.catalog_id,
                &assignment.catalog,
                &assignment.source,
            ) else {
                continue;
            };
            match names.last_mut() {
                Some(last)
                    if assignment.ordinal == previous + 1
                        && last.catalog_id == catalog_id
                        && last.profile_id == assignment.profile_id =>
                {
                    last.last.clone_from(&assignment.period);
                }
                _ => names.push(AppliedCatalog {
                    catalog_id,
                    catalog: catalog.clone(),
                    source: source.clone(),
                    profile_id: assignment.profile_id,
                    profile: assignment.profile.clone(),
                    first: assignment.period.clone(),
                    last: assignment.period.clone(),
                }),
            }
            previous = assignment.ordinal;
        }
        names
    }
}

pub(crate) async fn load(
    conn: &mut PgConnection,
    company: i64,
    selection: RuleSelection,
    periods: &[String],
) -> Result<Configuration, Problem> {
    let Some((first, last)) = periods.first().zip(periods.last()) else {
        return Err(Problem::input("Selecione um intervalo válido."));
    };
    let valid: bool = sqlx::query_scalar("SELECT
       ($1::bigint IS NULL OR EXISTS (SELECT FROM core.rubric_catalogs WHERE id=$1 AND active))
       AND ($2::bigint IS NULL OR EXISTS (SELECT FROM esocial.calculation_profiles WHERE id=$2 AND active))")
        .bind(selection.catalog_id).bind(selection.profile_id).fetch_one(&mut *conn).await?;
    if !valid {
        return Err(Problem::input(
            "Selecione um catálogo e um perfil disponíveis.",
        ));
    }
    let assignments = sqlx::query_as::<_, AssignedMonth>(
       r#"SELECT m.period,m.ordinal,c.id AS catalog_id,c.name AS catalog,c.source,p.id AS profile_id,p.name AS profile,
                 a."first" AS assignment_first,a."last" AS assignment_last
          FROM unnest($2::text[]) WITH ORDINALITY m(period,ordinal)
          LEFT JOIN LATERAL (
             SELECT a.catalog_id,a.profile_id,a."first",a."last" FROM esocial.company_catalogs a
              WHERE a.company_id=$1 AND m.period BETWEEN a."first" AND coalesce(a."last",'9999-12')
              ORDER BY a."first" DESC LIMIT 1
          ) a ON true
          LEFT JOIN core.rubric_catalogs c ON c.id=coalesce($3,a.catalog_id) AND c.active
          LEFT JOIN esocial.calculation_profiles p ON p.id=coalesce($4,a.profile_id) AND p.active AND c.id IS NOT NULL
          ORDER BY m.ordinal"#)
        .bind(company).bind(periods).bind(selection.catalog_id).bind(selection.profile_id)
        .fetch_all(&mut *conn).await?;
    let mut rows = sqlx::query_as::<_, RuleRow>(
       r#"SELECT code,rubric_table AS "table",effective_from AS "first",effective_until AS "last",
            description,include_value,count_hours,true AS company_exception,NULL::text AS nature,
            NULL::bigint AS definition_id,NULL::integer AS definition_revision,
            effective_from AS valid_first,effective_until AS valid_last
          FROM esocial.overtime_reporting_rules
          WHERE company_id=$1 AND effective_from<=$2 AND (effective_until IS NULL OR effective_until >= $3)
          LIMIT 5001"#).bind(company).bind(last).bind(first).fetch_all(&mut *conn).await?;
    if rows.len() > 5000 {
        return Err(Problem::too_large());
    }
    if !assignments.is_empty() {
        let months: Vec<_> = assignments.iter().map(|m| m.period.as_str()).collect();
        let catalogs: Vec<_> = assignments.iter().map(|m| m.catalog_id).collect();
        let profiles: Vec<_> = assignments.iter().map(|m| m.profile_id).collect();
        rows.extend(sqlx::query_as::<_, RuleRow>(
            r#"SELECT d.code,d."table",m.period AS "first",m.period AS "last",d.description,
                     r.include_value,r.count_hours,false AS company_exception,d.nature,
                     d.id AS definition_id,d.revision AS definition_revision,d."first" AS valid_first,d."last" AS valid_last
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
    Ok(Configuration {
        rules: rows
            .into_iter()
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
                provenance: Some(RuleProvenance {
                    definition_id: row.definition_id,
                    definition_revision: row.definition_revision,
                    first: row.valid_first,
                    last: row.valid_last,
                }),
            })
            .collect(),
        assignments,
        selection,
    })
}

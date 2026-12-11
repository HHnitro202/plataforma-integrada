use super::{revisions, Problem, Scope, Search, SAVE_PERMISSION};
use crate::{absence_http, auth::Principal, consultation_http};
use chrono::NaiveDate;
use module_esocial::{
    consultation::MAX_ITEMS,
    model::Decimal,
    payroll_averages::{self, Eligibility, Employment, EndSource, MonthEvidence, ReviewPolicy},
    payroll_review::{
        self, AbsencePeriod, Batch, Choices, DocumentedMonth, LinkChoice, LinkReview, PayrollLine,
        Period, Periods, Selection, PAGE_SIZE,
    },
};
use sqlx::{types::Json, FromRow, PgConnection, PgPool};
use std::collections::BTreeMap;

pub(super) async fn choices(pool: &PgPool, search: Search) -> Result<Choices, Problem> {
    let rows = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT r.id,coalesce(p.name,'Pessoa sem nome no cadastro'),r.matricula
         FROM esocial.employment_relationships r JOIN core.people p ON p.id=r.person_id
         WHERE r.company_id=$1 AND NOT r.cadastral_inactive
           AND ($2='' OR strpos(lower(p.name),lower($2))>0 OR strpos(lower(r.matricula),lower($2))>0)
         ORDER BY lower(p.name) NULLS LAST,r.id LIMIT $3 OFFSET $4",
    ).bind(search.empresa).bind(search.busca.trim()).bind(PAGE_SIZE as i64 + 1)
     .bind(i64::from(search.pagina) * PAGE_SIZE as i64).fetch_all(pool).await?;
    let mais = rows.len() > PAGE_SIZE;
    Ok(Choices {
        vinculos: rows
            .into_iter()
            .take(PAGE_SIZE)
            .map(|(vinculo, nome, matricula)| LinkChoice {
                vinculo,
                nome,
                matricula,
            })
            .collect(),
        mais,
    })
}

#[derive(FromRow)]
struct Link {
    id: i64,
    name: String,
    matricula: Option<String>,
    admissao: Option<NaiveDate>,
    desligamento: Option<NaiveDate>,
    desligamento_sem_data: bool,
}

pub(super) async fn consult(
    pool: &PgPool,
    principal: &Principal,
    scope: &Scope,
    selection: Vec<Selection>,
    ids: &[i64],
) -> Result<Batch, Problem> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='15s'")
        .execute(&mut *tx)
        .await?;
    let company = scope.window.empresa;
    principal
        .company_tx(&mut tx, "payroll.read", company)
        .await?;
    let pode_salvar = principal
        .scope_tx(&mut tx, SAVE_PERMISSION)
        .await?
        .contains(&company);
    if selection.is_empty() {
        tx.commit().await?;
        return Ok(Batch {
            pode_salvar,
            configuracao_aplicada: Vec::new(),
            vinculos: Vec::new(),
        });
    }
    let links = sqlx::query_as::<_, Link>(
        "SELECT r.id,coalesce(p.name,'Pessoa sem nome no cadastro') AS name,r.matricula,
                r.admission AS admissao,r.termination AS desligamento,
                coalesce(s.status='terminated',false) AND r.termination IS NULL AS desligamento_sem_data
         FROM esocial.employment_relationships r JOIN core.people p ON p.id=r.person_id
         LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id
         WHERE r.company_id=$1 AND r.id=ANY($2) AND NOT r.cadastral_inactive",
    ).bind(company).bind(ids).fetch_all(&mut *tx).await?;
    if links.len() != ids.len() {
        return Err(crate::auth::Error::Denied.into());
    }

    let mut evidence = BTreeMap::<i64, Vec<MonthEvidence>>::new();
    for (link, row) in
        absence_http::repository::load_batch(&mut tx, company, ids, &scope.months).await?
    {
        evidence.entry(link).or_default().push(row);
    }
    let mut saved = revisions::latest(&mut tx, scope, ids).await?;
    let mut movements = payroll_lines(&mut tx, company, ids, &scope.labels).await?;
    let config = configuration(&mut tx, scope).await?;
    let applied = config.months();
    tx.commit().await?;

    let mut links: BTreeMap<_, _> = links.into_iter().map(|link| (link.id, link)).collect();
    let mut vinculos = Vec::with_capacity(selection.len());
    for item in selection {
        let link = links
            .remove(&item.vinculo)
            .ok_or(crate::auth::Error::Denied)?;
        let revisao = saved.remove(&link.id).unwrap_or_default();
        let usado = item.rascunho.unwrap_or_else(|| revisao.estado.clone());
        let (periodos, months) = documented(
            scope,
            &link,
            evidence.get(&link.id).map_or(&[], Vec::as_slice),
        );
        let calculo = payroll_review::review(
            &usado,
            months,
            movements.remove(&link.id).unwrap_or_default(),
            &config.rules,
        )
        .map_err(|_| Problem::Calculation)?;
        let vinculo = LinkChoice {
            vinculo: link.id,
            nome: link.name,
            matricula: link.matricula,
        };
        vinculos.push(LinkReview {
            vinculo,
            revisao,
            usado,
            periodos,
            calculo,
        });
    }
    Ok(Batch {
        pode_salvar,
        configuracao_aplicada: applied,
        vinculos,
    })
}

pub(super) async fn configuration(
    conn: &mut PgConnection,
    scope: &Scope,
) -> Result<consultation_http::configuration::Configuration, Problem> {
    use axum::response::IntoResponse;
    consultation_http::configuration::load(
        conn,
        scope.window.empresa,
        scope.configuration,
        &scope.labels,
    )
    .await
    .map_err(|error| match error.into_response().status() {
        axum::http::StatusCode::BAD_REQUEST => Problem::Configuration,
        _ => crate::auth::Error::Unavailable.into(),
    })
}

fn documented(
    scope: &Scope,
    link: &Link,
    evidence: &[MonthEvidence],
) -> (Periods, Vec<DocumentedMonth>) {
    let employment = Employment {
        admissao: link.admissao,
        desligamento: link.desligamento,
        desligamento_sem_data: link.desligamento_sem_data,
    };
    let assessment = payroll_averages::assess(
        scope.calculation,
        scope.reference,
        employment,
        ReviewPolicy::RevisaoDocumentalV1,
        evidence,
    );
    let vacation = assessment.sugestao_ferias;
    let months = assessment
        .competencias
        .into_iter()
        .map(|month| {
            use payroll_averages::PayrollEvidence::*;
            let evidence = match month.remuneracao {
                RemuneracaoExistente => "remuneracao_existente",
                ValorZeroExplicito => "valor_zero_explicito",
                SemRemuneracaoPublicadaDoVinculo => "sem_remuneracao_publicada_do_vinculo",
                EvidenciaInsuficienteOuConflitante => "evidencia_insuficiente_ou_conflitante",
                SemInformacaoDaCompetencia => "sem_informacao_da_competencia",
            };
            DocumentedMonth {
                competencia: month.competencia,
                dias_na_janela: month.dias.dias_na_janela,
                dias_ferias: month.dias.dias_de_ferias_documentadas,
                dias_outros_afastamentos: month.dias.dias_de_outros_afastamentos_documentados,
                dias_afastamento_indeterminado: month.dias.dias_com_afastamento_indeterminado,
                candidata: month.elegibilidade_preliminar == Eligibility::Candidata,
                fora_da_vigencia: month.elegibilidade_preliminar == Eligibility::ForaDaVigencia,
                cobertura: evidence.into(),
                explicacao: month.explicacao.into(),
            }
        })
        .collect();
    let periods = Periods {
        aquisitivo: vacation.periodo_aquisitivo.map(|period| Period {
            inicio: period.inicio.to_string(),
            fim: period.fim.map(|day| day.to_string()),
            fim_sugerido: period.origem_fim == EndSource::SugeridoUmAno,
        }),
        gozo: vacation.periodo_gozo.map(|period| Period {
            inicio: period.inicio.to_string(),
            fim: period.fim.map(|day| day.to_string()),
            fim_sugerido: false,
        }),
        explicacao: vacation.explicacao.into(),
        afastamentos: evidence
            .iter()
            .flat_map(|month| &month.afastamentos)
            .map(|absence| {
                (
                    (absence.inicio, &absence.documento_inicio),
                    AbsencePeriod {
                        inicio: absence.inicio.to_string(),
                        fim: absence.termino.map(|end| end.to_string()),
                        motivo: absence.evidencia.reason.clone(),
                        documento_inicio: absence.documento_inicio.clone(),
                        documento_fim: absence.documento_termino.clone(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect(),
    };
    (periods, months)
}

#[derive(FromRow)]
struct Line {
    id: i64,
    competencia: String,
    code: String,
    rubric_table: String,
    amount: Decimal,
    quantity: Option<Decimal>,
    has_value_movement: bool,
    has_quantity_movement: bool,
    missing_quantity: bool,
    nature_groups: Json<Vec<Vec<String>>>,
}

async fn payroll_lines(
    conn: &mut PgConnection,
    company: i64,
    ids: &[i64],
    periods: &[String],
) -> Result<BTreeMap<i64, Vec<PayrollLine>>, Problem> {
    let rows = sqlx::query_as::<_, Line>(
        "SELECT relationship_id AS id,competence AS competencia,code,rubric_table,
                sum(amount) AS amount,sum(quantity) AS quantity,
                bool_or(amount<>0) AS has_value_movement,coalesce(bool_or(quantity<>0),false) AS has_quantity_movement,
                bool_or(quantity IS NULL) AS missing_quantity,jsonb_agg(DISTINCT natures) AS nature_groups
         FROM esocial.effective_remuneration
         WHERE company_id=$1 AND relationship_id=ANY($2) AND environment='1'
           AND assessment='1' AND period_kind='monthly' AND period=competence AND competence=ANY($3)
         GROUP BY relationship_id,competence,code,rubric_table LIMIT $4",
    ).bind(company).bind(ids).bind(periods).bind(MAX_ITEMS + 1).fetch_all(conn).await?;
    if rows.len() as i64 > MAX_ITEMS {
        return Err(Problem::Capacity);
    }
    let mut output = BTreeMap::<_, Vec<_>>::new();
    for row in rows {
        output.entry(row.id).or_default().push(PayrollLine {
            competencia: row.competencia,
            code: row.code,
            table: row.rubric_table,
            amount: row.amount,
            quantity: row.quantity,
            has_value_movement: row.has_value_movement,
            has_quantity_movement: row.has_quantity_movement,
            missing_quantity: row.missing_quantity,
            missing_nature: row.nature_groups.iter().any(Vec::is_empty),
            natures: row.nature_groups.0.into_iter().flatten().collect(),
        });
    }
    Ok(output)
}

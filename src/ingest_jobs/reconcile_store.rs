//! Transactional publication of an import's normalized candidates and affected decisions.
use module_esocial::business::{reconcile, Header};
use sqlx::{types::Json, PgConnection, Postgres, QueryBuilder};
use std::collections::BTreeSet;
use uuid::Uuid;

const PUBLICATION_LOCK: i64 = 21123;
const MAX_COMPONENT: i64 = 5_000;

pub async fn lock(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    // Held until the caller commits the source, graph decisions and job status.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(PUBLICATION_LOCK)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub(crate) async fn lock_review(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
        .bind(PUBLICATION_LOCK)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn publish(conn: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO esocial.remuneration_events
        (xml_hash,employer_kind,employer_number,environment,competence,assessment,cpf,kind,header)
        SELECT xml_hash,business->'header'->'authority'->>'kind',
          business->'header'->'authority'->>'number',business->'header'->'authority'->>'environment',
          business->'header'->>'competence',business->'header'->>'assessment',business->'header'->>'cpf',
          business->'header'->>'kind',business->'header'
        FROM esocial.archive_import_documents WHERE import_id=$1 AND business IS NOT NULL
        ON CONFLICT(xml_hash) DO NOTHING")
        .bind(id).execute(&mut *conn).await?;
    sqlx::query(
        "INSERT INTO esocial.remuneration_dependencies(dependency,xml_hash)
        SELECT key, d.xml_hash FROM esocial.archive_import_documents d
        CROSS JOIN LATERAL jsonb_array_elements_text(d.business->'dependencies') AS keys(key)
        WHERE d.import_id=$1 ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("INSERT INTO esocial.remuneration_items
        (xml_hash,ordinal,period_kind,period,matricula,category,demonstrative,establishment_kind,establishment_number,
         lotation,code,rubric_table,quantity,amount,factor,natures,declaration_group)
        SELECT d.xml_hash,n,item->>'period_kind',item->>'period',item->>'matricula',item->>'category',
          item->>'demonstrative',item->>'establishment_kind',item->>'establishment_number',item->>'lotation',
          item->>'code',item->>'rubric_table',(item->>'quantity')::numeric,(item->>'amount')::numeric,
          (item->>'factor')::numeric,item->'natures',(item->>'declaration_group')::integer
        FROM esocial.archive_import_documents d
        CROSS JOIN LATERAL jsonb_array_elements(d.business->'lines') WITH ORDINALITY AS lines(item,n)
        WHERE d.import_id=$1 ON CONFLICT DO NOTHING")
        .bind(id).execute(&mut *conn).await?;

    let mut pending: BTreeSet<String> = sqlx::query_scalar(
        "SELECT DISTINCT xml_hash
        FROM esocial.archive_import_documents WHERE import_id=$1 AND business IS NOT NULL",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    while let Some(seed) = pending.pop_first() {
        let headers = component(conn, &seed).await?;
        for header in &headers {
            pending.remove(&header.xml_hash);
        }
        for batch in reconcile(&headers).chunks(128) {
            let mut insertion = QueryBuilder::<Postgres>::new(
                "INSERT INTO esocial.remuneration_decisions
                (xml_hash,state,reason,related_hash) ",
            );
            insertion.push_values(batch, |mut row, decision| {
                row.push_bind(&decision.xml_hash)
                    .push_bind(decision.state)
                    .push_bind(decision.reason)
                    .push_bind(&decision.related_hash);
            });
            insertion.push(" ON CONFLICT(xml_hash) DO UPDATE SET state=EXCLUDED.state,
                reason=EXCLUDED.reason,related_hash=EXCLUDED.related_hash
                WHERE (remuneration_decisions.state,remuneration_decisions.reason,remuneration_decisions.related_hash)
                IS DISTINCT FROM (EXCLUDED.state,EXCLUDED.reason,EXCLUDED.related_hash)");
            insertion.build().execute(&mut *conn).await?;
        }
    }
    Ok(())
}

async fn component(conn: &mut PgConnection, seed: &str) -> Result<Vec<Header>, sqlx::Error> {
    let rows = sqlx::query_scalar::<_, Json<Header>>(
        "WITH RECURSIVE component(hash) AS (
        SELECT $1::text
        UNION
        SELECT other.xml_hash FROM component c
        JOIN esocial.remuneration_dependencies own ON own.xml_hash=c.hash
        JOIN esocial.remuneration_dependencies other USING (dependency)
        ) SELECT e.header FROM component c
        JOIN esocial.remuneration_events e ON e.xml_hash=c.hash LIMIT $2",
    )
    .bind(seed)
    .bind(MAX_COMPONENT + 1)
    .fetch_all(conn)
    .await?;
    if rows.len() > MAX_COMPONENT as usize {
        return Err(sqlx::Error::Protocol(
            "reconciliation component exceeds bound".into(),
        ));
    }
    Ok(rows.into_iter().map(|row| row.0).collect())
}

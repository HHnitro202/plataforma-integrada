use super::{Error, Principal, Result};
use sqlx::{PgPool, Postgres, Transaction};
use std::sync::OnceLock;
use uuid::Uuid;

// PostgreSQL 17 bounds the whole transaction, even if a disconnected client
// cannot deliver ROLLBACK immediately. A returned SQLx transaction owns rollback.
pub async fn begin(pool: &PgPool) -> sqlx::Result<Transaction<'static, Postgres>> {
    static LIMITS: OnceLock<(String, String)> = OnceLock::new();
    let limits = if let Some(configured) = LIMITS.get() {
        configured
    } else {
        let configured = limits().map_err(|error| sqlx::Error::Configuration(error.into()))?;
        LIMITS.get_or_init(|| configured)
    };
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT set_config('lock_timeout',$1,true),
         set_config('statement_timeout',$2,true),
         set_config('transaction_timeout',$2,true)",
    )
    .bind(&limits.0)
    .bind(&limits.1)
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}

fn limits() -> anyhow::Result<(String, String)> {
    fn seconds(name: &'static str, default: u32) -> anyhow::Result<u32> {
        let value = crate::config::setting(name)?
            .map(|value| value.parse::<u32>())
            .transpose()?
            .unwrap_or(default);
        anyhow::ensure!(
            (1..=120).contains(&value),
            "{name} must be between 1 and 120"
        );
        Ok(value)
    }

    let lock = seconds("PLATFORM_MUTATION_LOCK_SECONDS", 3)?;
    let operation = seconds("PLATFORM_MUTATION_SECONDS", 15)?;
    anyhow::ensure!(
        lock < operation,
        "Mutation lock timeout must be shorter than its operation deadline"
    );
    Ok((format!("{lock}s"), format!("{operation}s")))
}

pub async fn lock_subjects(tx: &mut Transaction<'_, Postgres>, subjects: &[Uuid]) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(18745,2)")
        .execute(&mut **tx)
        .await?;
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT hashtextextended(key::text,18745) k FROM unnest($1::uuid[]) key ORDER BY k"
    ).bind(subjects).fetch_all(&mut **tx).await?;
    for key in keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(key)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

impl Principal {
    /// Call before taking business locks. The fresh check after acquiring the
    /// guards orders this transaction against changes to the original actor.
    pub async fn guard(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        other: Option<Uuid>,
    ) -> Result<()> {
        let mut ids = vec![self.user_id];
        ids.extend(other);
        lock_subjects(tx, &ids).await?;
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS (
            SELECT FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
            WHERE s.id=$1 AND u.id=$2 AND s.revoked_at IS NULL AND u.disabled_at IS NULL
            AND s.credential_version=u.credential_version AND s.idle_until>clock_timestamp()
            AND s.absolute_until>clock_timestamp())",
        )
        .bind(self.session_id)
        .bind(self.user_id)
        .fetch_one(&mut **tx)
        .await?;
        live.then_some(()).ok_or(Error::Session)
    }

    pub async fn has_global_tx(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        permission: &str,
    ) -> Result<bool> {
        super::global(&mut **tx, self.user_id, self.session_id, permission).await
    }

    pub async fn global_tx(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        permission: &str,
    ) -> Result<()> {
        super::global(&mut **tx, self.user_id, self.session_id, permission)
            .await?
            .then_some(())
            .ok_or(Error::Denied)
    }

    pub async fn scope_tx(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        permission: &str,
    ) -> Result<Vec<i64>> {
        self.scope(&mut **tx, permission).await
    }

    pub async fn maintenance_tx(&self, tx: &mut Transaction<'_, Postgres>) -> Result<()> {
        self.guard(tx, None).await?;
        self.global_tx(tx, "users.manage").await?;
        self.global_tx(tx, "legacy.maintenance").await?;
        let scope = self
            .company_scope(&mut **tx, "imports.submit", true)
            .await?;
        if !scope.authorized() {
            return Err(Error::Denied);
        }
        let covered: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT FROM core.companies WHERE NOT(id=ANY($1)))",
        )
        .bind(scope.ids)
        .fetch_one(&mut **tx)
        .await?;
        covered.then_some(()).ok_or(Error::Denied)
    }

    pub async fn company_tx(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        permission: &str,
        company: i64,
    ) -> Result<()> {
        self.scope_tx(tx, permission)
            .await?
            .contains(&company)
            .then_some(())
            .ok_or(Error::Denied)
    }
}

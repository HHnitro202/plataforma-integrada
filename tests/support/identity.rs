// Synthetic identities for pre-existing domain regression suites. The browser
// suite exercises account enrollment and login through the normal application.
use axum::{
    extract::{ConnectInfo, Request},
    middleware::{from_fn, from_fn_with_state, Next},
    Router,
};
use platform_web::auth;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

pub const COOKIE: &str = concat!(
    "__Host-platform=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa;",
    "__Host-platform-csrf=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
);
pub const OTHER_COOKIE: &str = concat!(
    "__Host-platform=cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc;",
    "__Host-platform-csrf=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
);
const PROOF: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const ORIGIN: &str = "https://localhost";

pub async fn seed(owner: &PgPool, grant_new_companies: bool) {
    let id = Uuid::new_v4();
    let mut tx = owner.begin().await.unwrap();
    sqlx::query("INSERT INTO auth.users(id,login) VALUES($1,'fictional.admin')")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO auth.global_roles(user_id,role) VALUES($1,'administrator'),($1,'maintenance')",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO auth.company_roles(user_id,company_id,role) SELECT $1,id,'operator' FROM core.companies")
        .bind(id).execute(&mut *tx).await.unwrap();
    for token in ["a".repeat(64), "c".repeat(64)] {
        sqlx::query("INSERT INTO auth.sessions(id,user_id,digest,csrf_digest,credential_version,idle_until,absolute_until)
          VALUES($1,$2,$3,$4,0,now()+interval '1 hour',now()+interval '12 hours')")
            .bind(Uuid::new_v4()).bind(id).bind(Sha256::digest(token.as_bytes()).to_vec())
            .bind(Sha256::digest("b".repeat(64).as_bytes()).to_vec()).execute(&mut *tx).await.unwrap();
    }
    if grant_new_companies {
        sqlx::raw_sql(
            "CREATE FUNCTION auth.grant_fictional_company() RETURNS trigger
          LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
          BEGIN
            INSERT INTO auth.company_roles(user_id,company_id,role)
            SELECT id,NEW.id,'operator' FROM auth.users WHERE login='fictional.admin';
            RETURN NEW;
          END
          $$;
          CREATE TRIGGER fictional_grant AFTER INSERT ON core.companies
          FOR EACH ROW EXECUTE FUNCTION auth.grant_fictional_company()",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

pub fn secured(router: Router, pool: PgPool) -> Router {
    let service = auth::Service::new(
        pool,
        ORIGIN.into(),
        Some(("127.0.0.1".parse().unwrap(), PROOF.into())),
        3600,
        43200,
    )
    .unwrap();
    router
        .layer(from_fn_with_state(service, auth::protect))
        .layer(from_fn(|mut req: Request, next: Next| async move {
            req.extensions_mut().insert(ConnectInfo(
                "127.0.0.1:8080".parse::<std::net::SocketAddr>().unwrap(),
            ));
            let headers = req.headers_mut();
            for (key, value) in [
                ("origin", ORIGIN),
                ("x-platform-proxy-proof", PROOF),
                ("x-forwarded-proto", "https"),
                ("x-forwarded-for", "127.0.0.1"),
            ] {
                headers.insert(key, value.parse().unwrap());
            }
            if !headers.contains_key("cookie") {
                headers.insert("cookie", COOKIE.parse().unwrap());
            }
            next.run(req).await
        }))
}

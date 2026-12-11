use super::{Error, Principal, Result};
use axum::http::Method;
use sqlx::PgPool;

pub async fn authorize(db: &PgPool, who: &Principal, method: &Method, path: &str) -> Result<()> {
    let read = matches!(*method, Method::GET | Method::HEAD);
    let needs = match path {
        "/" | "/entrar" | "/sair" | "/ativar-conta" | "/conta/senha" | "/conta/sessoes"
        | "/ajuda" => return Ok(()),
        "/administracao" | "/administracao/" => return who.require_admin_console(db).await,
        "/administracao/usuarios"
        | "/administracao/sessoes"
        | "/administracao/funcoes"
        | "/administracao/empresas"
        | "/administracao/processamentos"
        | "/administracao/saude"
        | "/administracao/configuracoes"
        | "/administracao/diagnostico"
        | "/administracao/ajuda" => return who.global(db, "users.manage").await,
        "/administracao/auditoria" | "/administracao/seguranca" => {
            return who.global(db, "audit.read").await
        }
        "/api/platform-status" | "/api/admin-console-access" => return Ok(()),
        "/empresas" if who.has_global(db, "companies.create").await? => return Ok(()),
        "/api/working-companies" => return Ok(()),
        "/empresas"
        | "/departamento-pessoal/trabalhadores"
        | "/api/registry/companies/search"
        | "/api/registry/workers/search" => "registry.read",
        "/api/registry/companies" if !read => "registry.write",
        "/api/registry/workers" if !read => "registry.write",
        "/api/registry/people/search" | "/api/registry/people" => {
            return who.global(db, "people.identity").await
        }
        "/departamento-pessoal/importar-trabalhadores" | "/api/registry/files" => {
            return who.global(db, "people.identity").await
        }
        "/api/esocial/medias/revisao" => crate::payroll_workspace::SAVE_PERMISSION,
        "/esocial/medias"
        | "/api/esocial/medias/vinculos"
        | "/api/esocial/medias/conferir"
        | "/api/esocial/medias/periodos"
        | "/api/esocial/afastamentos/evidencia"
        | "/esocial/horas-extras/consulta"
        | "/api/esocial/consulta/empresas"
        | "/api/esocial/consulta/competencias"
        | "/api/esocial/consulta/periodos"
        | "/api/esocial/consulta/tela"
        | "/api/esocial/consulta" => "payroll.read",
        "/api/esocial/consulta/exportar/xlsx" => "payroll.export",
        "/esocial/rubricas" | "/esocial/rubricas/modelo.csv" => {
            return who.global(db, "rubrics.manage").await
        }
        "/esocial/importar" | "/esocial/previa" | "/api/esocial/preview" | "/api/esocial/files" => {
            return maintenance(db, who).await
        }
        "/esocial/pendencias"
        | "/api/esocial/pendencias"
        | "/api/esocial/pendencias/vinculos"
        | "/api/esocial/pendencias/vincular" => "relationships.resolve",
        "/api/esocial/rubricas" if read => {
            if who.has_global(db, "rubrics.manage").await? {
                return Ok(());
            } else {
                "payroll.read"
            }
        }
        _ if path.starts_with("/api/registry/previews/") || path == "/api/registry/previews" => {
            return who.global(db, "people.identity").await
        }
        _ if path.starts_with("/api/esocial/rubricas/") || path == "/api/esocial/rubricas" => {
            return who.global(db, "rubrics.manage").await
        }
        "/esocial/importacoes" | "/api/esocial/import-jobs" => "imports.history",
        _ if path.starts_with("/api/esocial/import-jobs/") && path.ends_with("/publication") => {
            "imports.history"
        }
        _ if path.starts_with("/api/esocial/import-jobs/")
            || path == "/api/esocial/import-jobs"
            || path == "/api/esocial/files"
            || path == "/api/esocial/preview"
            || path.starts_with("/api/esocial/import/")
            || path.starts_with("/api/esocial/pendencias") =>
        {
            return maintenance(db, who).await
        }
        _ => return Err(Error::Denied),
    };
    if who.can_use_company_permission(db, needs).await? {
        Ok(())
    } else if path == "/api/registry/companies" {
        who.global(db, "companies.create").await
    } else {
        Err(Error::Denied)
    }
}

async fn maintenance(db: &PgPool, who: &Principal) -> Result<()> {
    who.global(db, "users.manage").await?;
    who.global(db, "legacy.maintenance").await?;
    let scope = who.company_scope(db, "imports.submit", true).await?;
    if !scope.authorized() {
        return Err(Error::Denied);
    }
    let covers_registry: bool =
        sqlx::query_scalar("SELECT NOT EXISTS (SELECT FROM core.companies WHERE NOT(id=ANY($1)))")
            .bind(scope.ids)
            .fetch_one(db)
            .await?;
    covers_registry.then_some(()).ok_or(Error::Denied)
}

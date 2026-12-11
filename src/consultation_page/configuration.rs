use leptos::prelude::*;
use module_esocial::consultation::AppliedMonth;

#[component]
pub(crate) fn AppliedConfiguration(
    months: Vec<AppliedMonth>,
    #[prop(default = "Configuração aplicada")] title: &'static str,
) -> impl IntoView {
    if months.is_empty() {
        return ().into_any();
    }
    let gaps = months
        .iter()
        .filter(|month| month.catalogo_id.is_none() || month.perfil_id.is_none())
        .count();
    view! {
        <details class="consultation-rules consultation-configuration">
            <summary>{title} {if gaps > 0 { format!(" · {gaps} competência(s) sem catálogo ou perfil") } else { String::new() }}</summary>
            <div class="payroll-table-wrap" role="region" aria-label=title tabindex="0">
                <table class="payroll-table">
                    <thead><tr><th scope="col">"Competência"</th><th scope="col">"Catálogo"</th>
                        <th scope="col">"Perfil"</th><th scope="col">"Vigência da atribuição"</th></tr></thead>
                    <tbody>{months.into_iter().map(|month| {
                        let catalog = choice(month.catalogo, month.catalogo_id, month.catalogo_explicito);
                        let profile = choice(month.perfil, month.perfil_id, month.perfil_explicito);
                        let validity = match month.atribuicao_inicio {
                            Some(first) if !month.catalogo_explicito || !month.perfil_explicito =>
                                format!("{first} a {}", month.atribuicao_fim.as_deref().unwrap_or("sem término")),
                            _ => "—".into(),
                        };
                        view!{<tr><th scope="row">{month.competencia}</th><td>{catalog}</td><td>{profile}</td><td>{validity}</td></tr>}
                    }).collect_view()}</tbody>
                </table>
            </div>
        </details>
    }.into_any()
}

fn choice(name: Option<String>, id: Option<i64>, explicit: bool) -> String {
    let origin = if explicit {
        "Seleção explícita"
    } else {
        "Atribuição automática"
    };
    match (name, id) {
        (Some(name), Some(id)) => format!("{name} (#{id}) · {origin}"),
        _ => format!("Sem configuração aplicável · {origin}"),
    }
}

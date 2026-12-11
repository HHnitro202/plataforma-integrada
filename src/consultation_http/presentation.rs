//! Prepare report display values on the server without changing the exact report.
use crate::{
    consultation_view::*,
    esocial::{currency, number},
};
use module_esocial::{consultation::*, model::Decimal};
use std::collections::BTreeMap;

fn coverage(worker: &Worker) -> String {
    let mut descriptions = Vec::new();
    if worker.totals.is_none() {
        descriptions.push("Sem remuneração efetiva");
    }
    if worker.unresolved_identity {
        descriptions.push("Identidade ou vínculo a resolver");
    }
    if worker.pending {
        descriptions.push("Eventos em reconciliação");
    }
    if worker
        .months
        .iter()
        .any(|month| month.coverage == MonthCoverage::ExpectedMissing && !month.pending)
    {
        descriptions.push("Remuneração esperada ausente");
    }
    if worker
        .months
        .iter()
        .any(|month| month.coverage == MonthCoverage::Unknown && !month.pending)
    {
        descriptions.push("Cobertura do vínculo desconhecida");
    }
    if worker.unclassified {
        descriptions.push("Rubricas sem classificação");
    }
    if worker
        .totals
        .as_ref()
        .is_some_and(|totals| totals.incomplete_hours)
    {
        descriptions.push("Horas parciais");
    }
    if descriptions.is_empty() {
        descriptions.push("Remuneração disponível");
    }
    descriptions.join(" · ")
}

fn amount(figures: Option<&Figures>) -> String {
    figures.map_or_else(|| "—".into(), |totals| currency(totals.value))
}

fn hours(figures: Option<&Figures>) -> String {
    figures.map_or_else(
        || "—".into(),
        |totals| {
            let value = number(totals.hours, 2);
            if totals.incomplete_hours {
                format!("{value} (parcial)")
            } else {
                value
            }
        },
    )
}

fn month_coverage(month: &Month) -> &'static str {
    if month.pending {
        return "Eventos pendentes de reconciliação";
    }
    match month.coverage {
        MonthCoverage::Effective => "Remuneração efetiva disponível",
        MonthCoverage::BeforeAdmission => "Antes da admissão",
        MonthCoverage::AfterTermination => "Após o desligamento",
        MonthCoverage::BetweenRelationships => "Entre vínculos",
        MonthCoverage::ExpectedMissing => "Remuneração esperada ausente",
        MonthCoverage::Unknown => "Cobertura do vínculo desconhecida",
    }
}

fn applied_filters(query: &Query) -> String {
    let group = if query.group == GroupBy::Person {
        "Por CPF"
    } else {
        "Por vínculo"
    };
    let coverage = match query.coverage {
        CoverageFilter::WithRemuneration => "Com remuneração ou evento pendente",
        CoverageFilter::All => "Inclui cadastrados sem remuneração",
        CoverageFilter::WithoutRemuneration => "Somente sem remuneração efetiva",
    };
    let overtime = match query.overtime {
        OvertimeFilter::All => "Todos os resultados",
        OvertimeFilter::WithOvertime => "Com horas ou valores considerados",
        OvertimeFilter::Zero => "Com zero confirmado",
    };
    let sort = match query.sort {
        Sort::Name => "Nome",
        Sort::Value => "Maior valor",
        Sort::Hours => "Maior quantidade de horas",
    };
    let mut filters = vec![
        format!("{} a {}", query.first, query.last),
        query
            .status
            .map(|status| format!("Situação atual · {}", status.label()))
            .unwrap_or_else(|| "Todas as situações atuais".into()),
        group.into(),
        coverage.into(),
        overtime.into(),
        format!("Ordem · {sort}"),
    ];
    if query.reference_profile {
        filters.push("Perfil da planilha de referência".into());
    } else {
        if query.catalog_id.is_none() {
            filters.push("Catálogo associado à empresa".into());
        }
        if query.profile_id.is_none() {
            filters.push("Perfil associado à empresa".into());
        }
    }
    for (label, term) in [
        ("Nome", &query.name),
        ("CPF", &query.cpf),
        ("Matrícula", &query.matricula),
    ] {
        if !term.trim().is_empty() {
            filters.push(format!("{label} · {}", term.trim()));
        }
    }
    if let Some(rate) = effective_rate(query) {
        let percentage = (rate * Decimal::from(100)).normalize();
        filters.push(format!(
            "Percentual · {}%",
            number(percentage, percentage.scale())
        ));
    }
    if !query.overrides.is_empty() {
        filters.push(format!("Ajustes temporários · {}", query.overrides.len()));
    }
    filters.join(" · ")
}

fn format_average_warning(
    coverage: &CoverageSummary,
    unclassified: bool,
    pending_company: bool,
) -> String {
    let mut reasons = Vec::new();
    if unclassified {
        reasons.push("rubricas a revisar".into());
    }
    if coverage.expected_missing > 0 {
        reasons.push(format!(
            "remuneração esperada ausente em {} trabalhador-mês",
            coverage.expected_missing
        ));
    }
    if coverage.unknown > 0 {
        reasons.push(format!(
            "cobertura do vínculo desconhecida em {} trabalhador-mês",
            coverage.unknown
        ));
    }
    if pending_company {
        reasons.push("eventos pendentes".into());
    }
    if coverage.missing_quantities {
        reasons.push("quantidades de horas ausentes".into());
    }
    format!("Médias parciais. {}.", reasons.join(" · "))
}

pub(super) fn report(
    query: &Query,
    mut report: Report,
    configuracao_aplicada: Vec<AppliedMonth>,
) -> ReportView {
    let columns = report.columns.len();
    let detail = report
        .detail
        .take()
        .map(|detail| worker_detail(detail, &report));
    let missing_periods: Vec<_> = report
        .periods
        .iter()
        .filter(|period| !report.company_periods.contains(period))
        .cloned()
        .collect();
    let period_summary = format!(
        "{} competências selecionadas · {} com remuneração efetiva da empresa · {} sem remuneração efetiva da empresa",
        report.periods.len(), report.company_periods.len(), missing_periods.len()
    );
    ReportView {
        company: report.company.clone(),
        periods: report.periods.clone(),
        workers: report
            .workers
            .into_iter()
            .map(|worker| worker_view(worker, columns))
            .collect(),
        columns: report.columns,
        monthly_totals: report.monthly_totals.into_iter().map(month_view).collect(),
        rubrics: rubric_views(
            columns,
            report.totals.as_ref(),
            &report.rubric_totals,
            &report.rubric_averages,
        ),
        totals: figures(report.totals.as_ref()),
        average: average(report.average.as_ref()),
        monthly_divisor: report.monthly_divisor,
        divisor_label: format!(
            "{} · Divisor mensal: {}",
            report.average_method.label(),
            report.monthly_divisor
        ),
        has_percentage: report.percentage.is_some(),
        percentage: percentage(report.percentage.as_ref()),
        catalogs: report.catalogs,
        configuracao_aplicada,
        applied_filters: applied_filters(query),
        period_summary,
        missing_periods,
        status_restricted: query.status.is_some(),
        unclassified: report.unclassified,
        classification_issues: report.classification_issues,
        average_warning: report
            .average
            .as_ref()
            .filter(|average| average.provisional)
            .map(|_| {
                format_average_warning(
                    &report.coverage,
                    report.unclassified,
                    report.pending_company,
                )
            }),
        pending_company: report.pending_company,
        page: report.page,
        page_count: report.page_count,
        worker_count: report.worker_count,
        workers_with_remuneration: report.workers_with_remuneration,
        detail,
    }
}

fn figures(value: Option<&Figures>) -> FiguresView {
    FiguresView {
        value: amount(value),
        hours: hours(value),
    }
}

fn average(value: Option<&MonthlyAverage>) -> FiguresView {
    let Some(value) = value else {
        return figures(None);
    };
    let suffix = if value.provisional { " (parcial)" } else { "" };
    FiguresView {
        value: format!("{}{suffix}", currency(value.value)),
        hours: format!("{}{suffix}", number(value.hours, 2)),
    }
}

fn percentage(value: Option<&Percentage>) -> PercentageView {
    let format = |field: fn(&Percentage) -> Decimal| {
        value.map_or_else(|| "—".into(), |value| currency(field(value)))
    };
    PercentageView {
        base: format(|value| value.base),
        additional: format(|value| value.additional),
        final_amount: format(|value| value.final_amount),
    }
}

fn month_view(month: Month) -> MonthView {
    MonthView {
        figures: figures(month.figures.as_ref()),
        pending: month.pending,
        coverage: month_coverage(&month).into(),
    }
}

fn rubric_views(
    columns: usize,
    totals: Option<&Figures>,
    figures_by_rubric: &BTreeMap<usize, Figures>,
    averages: &BTreeMap<usize, MonthlyAverage>,
) -> Vec<RubricView> {
    let zero = Figures::default();
    (0..columns)
        .map(|index| {
            let totals = figures(totals.map(|_| figures_by_rubric.get(&index).unwrap_or(&zero)));
            RubricView {
                figures: format!("{} · {} h", totals.value, totals.hours),
                average: averages.get(&index).map(|value| {
                    let display = average(Some(value));
                    format!("Média: {} · {} h", display.value, display.hours)
                }),
            }
        })
        .collect()
}

fn worker_view(worker: Worker, columns: usize) -> WorkerView {
    let coverage = coverage(&worker);
    WorkerView {
        key: worker.key,
        name: worker.name.unwrap_or_else(|| "Nome não cadastrado".into()),
        matriculas: worker.matriculas,
        months: worker.months.into_iter().map(month_view).collect(),
        coverage,
        totals: figures(worker.totals.as_ref()),
        rubrics: rubric_views(
            columns,
            worker.totals.as_ref(),
            &worker.rubrics,
            &worker.rubric_averages,
        ),
        average: average(worker.average.as_ref()),
        percentage: percentage(worker.percentage.as_ref()),
    }
}

fn worker_detail(mut detail: Detail, report: &Report) -> DetailView {
    let months = detail
        .worker
        .months
        .iter()
        .zip(detail.profile_months)
        .map(|(month, profile)| {
            let coverage = if report.company_periods.contains(&month.period) {
                month_coverage(month)
            } else {
                "Sem remuneração efetiva da empresa"
            };
            ProfileMonthView {
                period: month.period.clone(),
                coverage: coverage.into(),
                figures: figures(month.figures.as_ref()),
                rubrics: profile
                    .rubrics
                    .into_iter()
                    .map(|line| {
                        let availability = if line.present {
                            "Consta no evento"
                        } else if line.figures.is_some() {
                            "Rubrica ausente no evento"
                        } else {
                            coverage
                        };
                        ProfileLineView {
                            rubric: line.rubric,
                            description: line.description,
                            include_value: line.include_value,
                            count_hours: line.count_hours,
                            coverage: availability.into(),
                            figures: figures(line.figures.as_ref()),
                        }
                    })
                    .collect(),
            }
        })
        .collect();
    let employments = std::mem::take(&mut detail.worker.employments);
    DetailView {
        worker: worker_view(detail.worker, report.columns.len()),
        employments,
        months,
        sources: detail.sources,
        more_sources: detail.more_sources,
        original_items: detail
            .original_items
            .into_iter()
            .map(|item| OriginalItemView {
                period: item.period,
                competence: item.assessed_competence,
                rubric: item.rubric,
                matricula: item.matricula,
                quantity: original_quantity(item.quantity),
                amount: currency(item.amount),
                factor: original_quantity(item.factor),
                natures: item.natures,
            })
            .collect(),
    }
}

fn original_quantity(value: Option<Decimal>) -> String {
    value.map_or_else(
        || "—".into(),
        |value| number(value, value.normalize().scale().max(2)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_exact_report_values_and_preserves_missing_amounts() {
        let totals = Figures {
            value: Decimal::new(123455, 3),
            hours: Decimal::new(2225, 3),
            incomplete_hours: true,
        };
        let shown = figures(Some(&totals));
        assert_eq!(shown.value, "R$\u{a0}123,46");
        assert_eq!(shown.hours, "2,23 (parcial)");
        assert_eq!(totals.value, Decimal::new(123455, 3));
        assert_eq!(figures(None).value, "—");
        assert_eq!(
            rubric_views(1, Some(&totals), &BTreeMap::new(), &BTreeMap::new())[0].figures,
            "R$\u{a0}0,00 · 0,00 h"
        );
        assert_eq!(
            rubric_views(1, None, &BTreeMap::new(), &BTreeMap::new())[0].figures,
            "— · — h"
        );
    }
}

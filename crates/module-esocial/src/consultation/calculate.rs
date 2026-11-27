use super::*;
use crate::payroll::{add, additional, included, REFERENCE_PROFILE};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

pub struct Registration {
    pub cpf: String,
    pub name: Option<String>,
    pub employment: Employment,
}

pub struct Remuneration {
    pub cpf: String,
    pub name: Option<String>,
    pub relationship: Option<i64>,
    pub source_group: Option<String>,
    pub matricula: Option<String>,
    pub period: String,
    pub code: String,
    pub table: String,
    pub quantity: Option<Decimal>,
    pub missing_quantity: bool,
    pub amount: Decimal,
}

pub struct Rule {
    pub key: RubricKey,
    pub first: String,
    pub last: Option<String>,
    pub description: String,
    pub include_value: Option<bool>,
    pub count_hours: Option<bool>,
    pub company_exception: bool,
}

pub struct Pending {
    pub cpf: Option<String>,
    pub name: Option<String>,
    pub period: String,
}

pub struct Dataset {
    pub company: CompanyOption,
    pub catalogs: Vec<AppliedCatalog>,
    pub registrations: Vec<Registration>,
    pub remuneration: Vec<Remuneration>,
    pub rules: Vec<Rule>,
    pub pending: Vec<Pending>,
}

pub const PAGE_SIZE: usize = 25;
pub const MAX_ITEMS: i64 = 100_000;

#[derive(Debug)]
pub struct TooManyRubrics;

impl std::fmt::Display for TooManyRubrics {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("report rubric limit exceeded")
    }
}

impl std::error::Error for TooManyRubrics {}

#[derive(Default)]
struct Group {
    name: Option<String>,
    matriculas: BTreeSet<String>,
    employments: Vec<Employment>,
    months: BTreeMap<String, Figures>,
    rubrics: BTreeMap<RubricKey, Figures>,
    detail: BTreeMap<(String, RubricKey), DetailLine>,
    unresolved: bool,
    unclassified: bool,
}

impl Figures {
    fn accumulate(&mut self, other: &Self) -> Result<()> {
        self.value = add(self.value, other.value)?;
        self.hours = add(self.hours, other.hours)?;
        self.incomplete_hours |= other.incomplete_hours;
        Ok(())
    }
}

fn worker_key(
    cpf: String,
    relationship: Option<i64>,
    matricula: Option<String>,
    source_group: Option<String>,
    group: GroupBy,
) -> WorkerKey {
    let contract = (group == GroupBy::Relationship).then(|| {
        if let Some(id) = relationship {
            ContractKey::Registered(id)
        } else if let Some(source_group) = source_group {
            ContractKey::SourceGroup(source_group)
        } else {
            ContractKey::Unregistered(matricula)
        }
    });
    WorkerKey { cpf, contract }
}

fn matches_worker(query: &Query, cpf: &str, name: Option<&str>, matricula: Option<&str>) -> bool {
    (query.cpf.is_empty() || cpf.contains(&query.cpf))
        && (query.name.is_empty()
            || name.is_some_and(|name| name.to_lowercase().contains(&query.name)))
        && (query.matricula.is_empty()
            || matricula
                .is_some_and(|matricula| matricula.to_lowercase().contains(&query.matricula)))
}

struct Rules<'a> {
    rules: BTreeMap<&'a RubricKey, Vec<&'a Rule>>,
    overrides: BTreeMap<&'a RubricKey, &'a Inclusion>,
    reference: bool,
}

impl<'a> Rules<'a> {
    fn new(query: &'a Query, available: &'a [Rule]) -> Self {
        let mut rules = BTreeMap::<_, Vec<_>>::new();
        for rule in available {
            rules.entry(&rule.key).or_default().push(rule);
        }
        for versions in rules.values_mut() {
            versions.sort_unstable_by(|left, right| {
                (right.company_exception, &right.first).cmp(&(left.company_exception, &left.first))
            });
        }
        Self {
            rules,
            overrides: query
                .overrides
                .iter()
                .map(|item| (&item.rubric, item))
                .collect(),
            reference: query.reference_profile,
        }
    }

    fn observed_key(&self, line: &Remuneration) -> Option<RubricKey> {
        if self.reference && !REFERENCE_PROFILE.iter().any(|rule| rule.code == line.code) {
            return None;
        }
        Some(RubricKey {
            code: line.code.clone(),
            table: (!self.reference).then(|| line.table.clone()),
        })
    }

    fn resolve(&self, key: &RubricKey, period: &str) -> Rubric {
        let wildcard = RubricKey {
            code: key.code.clone(),
            table: None,
        };
        let lookup = |key: &RubricKey| {
            self.rules.get(key).and_then(|versions| {
                versions
                    .iter()
                    .find(|rule| {
                        rule.first.as_str() <= period
                            && rule.last.as_deref().is_none_or(|last| period <= last)
                    })
                    .copied()
            })
        };
        let (description, mut include_value, mut count_hours) = if self.reference {
            REFERENCE_PROFILE
                .iter()
                .find(|rule| rule.code == key.code)
                .map(|rule| {
                    (
                        rule.description,
                        Some(rule.include_value),
                        Some(rule.count_hours),
                    )
                })
        } else {
            let exact = lookup(key);
            let fallback = lookup(&wildcard);
            let matching = if fallback.is_some_and(|rule| rule.company_exception)
                && exact.is_none_or(|rule| !rule.company_exception)
            {
                fallback
            } else {
                exact.or(fallback)
            };
            matching.map(|rule| {
                (
                    rule.description.as_str(),
                    rule.include_value,
                    rule.count_hours,
                )
            })
        }
        .unwrap_or(("Sem classificação", None, None));
        if let Some(flags) = self.overrides.get(key) {
            include_value = flags.include_value.or(include_value);
            count_hours = flags.count_hours.or(count_hours);
        }
        Rubric {
            key: key.clone(),
            description: description.into(),
            include_value: include_value.unwrap_or(false),
            count_hours: count_hours.unwrap_or(false),
            unclassified: include_value.is_none() || count_hours.is_none(),
            mixed: false,
        }
    }
}

fn rate(query: &Query) -> Option<Decimal> {
    query
        .rate
        .or_else(|| query.reference_profile.then(|| Decimal::new(45, 3)))
}

fn percentage(figures: Option<&Figures>, rate: Option<Decimal>) -> Result<Option<Percentage>> {
    let (Some(figures), Some(rate)) = (figures, rate) else {
        return Ok(None);
    };
    let base = figures.value;
    let additional = additional(base, rate)?;
    Ok(Some(Percentage {
        base,
        additional,
        final_amount: add(base, additional)?,
    }))
}

fn month_rows(
    periods: &[String],
    known: &BTreeMap<String, Figures>,
    pending: Option<&BTreeSet<String>>,
) -> Vec<Month> {
    periods
        .iter()
        .map(|period| Month {
            period: period.clone(),
            figures: known.get(period).cloned(),
            pending: pending.is_some_and(|set| set.contains(period)),
        })
        .collect()
}

fn figures_over<'a>(items: impl Iterator<Item = &'a Figures>) -> Result<Option<Figures>> {
    let mut totals: Option<Figures> = None;
    for figures in items {
        totals
            .get_or_insert_with(Figures::default)
            .accumulate(figures)?;
    }
    Ok(totals)
}

fn include_group(
    query: &Query,
    totals: Option<&Figures>,
    pending: bool,
    unclassified: bool,
) -> bool {
    let coverage = match query.coverage {
        CoverageFilter::WithRemuneration => totals.is_some() || pending,
        CoverageFilter::All => true,
        CoverageFilter::WithoutRemuneration => totals.is_none(),
    };
    coverage
        && match query.overtime {
            OvertimeFilter::All => true,
            OvertimeFilter::WithOvertime => {
                totals.is_some_and(|f| !f.hours.is_zero() || !f.value.is_zero())
            }
            OvertimeFilter::Zero => {
                !pending
                    && !unclassified
                    && totals.is_some_and(|f| {
                        !f.incomplete_hours && f.hours.is_zero() && f.value.is_zero()
                    })
            }
        }
}

pub fn calculate(query: &Query, periods: Vec<String>, input: Dataset) -> Result<Report> {
    report(query, periods, input, true).map(|complete| complete.summary)
}

pub fn monthly_divisor(first: &str, last: &str, method: AverageMethod) -> Result<u32> {
    fn index(period: &str) -> Result<i32> {
        anyhow::ensure!(crate::business::is_month(period), "invalid monthly period");
        let year = period[..4].parse::<i32>()?;
        anyhow::ensure!(year > 0, "invalid monthly year");
        Ok(year * 12 + period[5..].parse::<i32>()?)
    }
    let elapsed = u32::try_from(index(last)? - index(first)?)?;
    Ok(match method {
        AverageMethod::Elapsed => elapsed.max(1),
        AverageMethod::Inclusive => elapsed + 1,
    })
}

fn average(figures: &Figures, divisor: u32, partial: bool) -> Result<MonthlyAverage> {
    let count = Decimal::from(divisor);
    Ok(MonthlyAverage {
        value: figures
            .value
            .checked_div(count)
            .ok_or_else(|| anyhow::anyhow!("average value exceeds decimal precision"))?,
        hours: figures
            .hours
            .checked_div(count)
            .ok_or_else(|| anyhow::anyhow!("average hours exceeds decimal precision"))?,
        provisional: partial || figures.incomplete_hours,
    })
}

pub struct CompleteReport {
    pub summary: Report,
    pub worker_lines: BTreeMap<WorkerKey, Vec<DetailLine>>,
}

/// Return all filtered workers and their detail lines from the same snapshot for downstream reports.
pub fn calculate_all(
    query: &Query,
    periods: Vec<String>,
    input: Dataset,
) -> Result<CompleteReport> {
    report(query, periods, input, false)
}

fn report(
    query: &Query,
    periods: Vec<String>,
    input: Dataset,
    paginate: bool,
) -> Result<CompleteReport> {
    let divisor = monthly_divisor(&query.first, &query.last, query.average_method)?;
    let rules = Rules::new(query, &input.rules);
    let eligible_relationships: BTreeSet<_> = input
        .registrations
        .iter()
        .filter(|row| {
            query
                .status
                .is_none_or(|status| status == row.employment.status)
        })
        .map(|row| row.employment.id)
        .collect();
    let mut groups = BTreeMap::<WorkerKey, Group>::new();
    for row in input.registrations {
        if !eligible_relationships.contains(&row.employment.id)
            || !matches_worker(
                query,
                &row.cpf,
                row.name.as_deref(),
                row.employment.matricula.as_deref(),
            )
        {
            continue;
        }
        let key = worker_key(
            row.cpf,
            Some(row.employment.id),
            row.employment.matricula.clone(),
            None,
            query.group,
        );
        let group = groups.entry(key).or_default();
        group.name = row.name;
        group.matriculas.extend(row.employment.matricula.clone());
        group.employments.push(row.employment);
    }

    let mut columns = BTreeSet::new();
    for row in input.remuneration {
        if row.period < query.first
            || row.period > query.last
            || !matches_worker(
                query,
                &row.cpf,
                row.name.as_deref(),
                row.matricula.as_deref(),
            )
            || (query.status.is_some()
                && !row
                    .relationship
                    .is_some_and(|id| eligible_relationships.contains(&id)))
        {
            continue;
        }
        let rubric = rules.observed_key(&row);
        let key = worker_key(
            row.cpf,
            row.relationship,
            row.matricula.clone(),
            row.source_group,
            query.group,
        );
        let keep_detail = !paginate || query.worker.as_ref() == Some(&key);
        let group = groups.entry(key).or_default();
        group.name = group.name.take().or(row.name);
        group.matriculas.extend(row.matricula);
        group.unresolved |= row.relationship.is_none();
        let month = group.months.entry(row.period.clone()).or_default();
        let Some(rubric) = rubric else { continue };
        let flags = rules.resolve(&rubric, &row.period);
        columns.insert(rubric.clone());
        group.unclassified |= flags.unclassified;
        let figures = Figures {
            hours: included(row.quantity.unwrap_or_default(), flags.count_hours),
            value: included(row.amount, flags.include_value),
            incomplete_hours: flags.count_hours && row.missing_quantity,
        };
        month.accumulate(&figures)?;
        group
            .rubrics
            .entry(rubric.clone())
            .or_default()
            .accumulate(&figures)?;
        if keep_detail {
            let line = group
                .detail
                .entry((row.period.clone(), rubric.clone()))
                .or_insert(DetailLine {
                    period: row.period,
                    rubric,
                    description: flags.description,
                    raw_quantity: None,
                    raw_value: Decimal::ZERO,
                    missing_quantity: false,
                    include_value: flags.include_value,
                    count_hours: flags.count_hours,
                    unclassified: flags.unclassified,
                    figures: Figures::default(),
                });
            if let Some(quantity) = row.quantity {
                line.raw_quantity = Some(add(line.raw_quantity.unwrap_or_default(), quantity)?);
            }
            line.raw_value = add(line.raw_value, row.amount)?;
            line.missing_quantity |= row.missing_quantity;
            line.figures.accumulate(&figures)?;
        }
    }

    let mut pending_by_cpf = BTreeMap::<_, BTreeSet<_>>::new();
    let pending_company = !input.pending.is_empty();
    let mut pending_company_periods = BTreeSet::new();
    for row in input.pending {
        if let Some(cpf) = row.cpf {
            let lowest = WorkerKey {
                cpf: cpf.clone(),
                contract: None,
            };
            if query.status.is_none()
                && matches_worker(query, &cpf, row.name.as_deref(), None)
                && !groups
                    .range(lowest..)
                    .next()
                    .is_some_and(|(key, _)| key.cpf == cpf)
            {
                let key = worker_key(cpf.clone(), None, None, None, query.group);
                groups.insert(
                    key,
                    Group {
                        name: row.name,
                        unresolved: true,
                        ..Group::default()
                    },
                );
            }
            pending_by_cpf.entry(cpf).or_default().insert(row.period);
        } else {
            pending_company_periods.insert(row.period);
        }
    }

    // Include configured columns even if no matching line appeared during the period.
    let columns: Vec<_> = if query.reference_profile {
        REFERENCE_PROFILE
            .iter()
            .map(|rule| RubricKey {
                code: rule.code.into(),
                table: None,
            })
            .collect()
    } else {
        for rule in &input.rules {
            if rule.first <= query.last
                && (rule.key.table.is_some()
                    || !columns.iter().any(|key| key.code == rule.key.code))
            {
                columns.insert(rule.key.clone());
            }
        }
        columns.into_iter().collect()
    };
    let indices: BTreeMap<_, _> = columns
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, key)| (key, i))
        .collect();
    if columns.len() > 512 {
        return Err(TooManyRubrics.into());
    }
    let columns = columns
        .iter()
        .map(|key| {
            let mut final_flags = rules.resolve(key, &query.last);
            for period in &periods {
                let flags = rules.resolve(key, period);
                final_flags.mixed |= flags.include_value != final_flags.include_value
                    || flags.count_hours != final_flags.count_hours
                    || flags.description != final_flags.description
                    || flags.unclassified != final_flags.unclassified;
            }
            final_flags
        })
        .collect();

    let mut workers = Vec::new();
    let mut totals_by_month = BTreeMap::<_, Figures>::new();
    let mut totals_by_rubric = BTreeMap::<_, Figures>::new();
    let mut detail = None;
    let mut worker_lines = BTreeMap::new();
    let mut provisional = pending_company;
    let mut unclassified = false;
    for (key, group) in groups {
        let totals = figures_over(group.months.values())?;
        let pending = pending_by_cpf.get(&key.cpf);
        unclassified |= group.unclassified;
        if !include_group(
            query,
            totals.as_ref(),
            pending.is_some(),
            group.unclassified,
        ) {
            continue;
        }
        for (period, figures) in &group.months {
            totals_by_month
                .entry(period.clone())
                .or_default()
                .accumulate(figures)?;
        }
        if let Some(pending) = pending {
            pending_company_periods.extend(pending.iter().cloned());
        }
        let mut rubrics = BTreeMap::new();
        for (key, figures) in group.rubrics {
            let index = indices[&key];
            totals_by_rubric
                .entry(index)
                .or_default()
                .accumulate(&figures)?;
            rubrics.insert(index, figures);
        }
        let partial =
            group.unclassified || pending.is_some() || group.months.len() != periods.len();
        provisional |= partial;
        let rubric_averages = rubrics
            .iter()
            .map(|(&index, figures)| Ok((index, average(figures, divisor, partial)?)))
            .collect::<Result<_>>()?;
        let worker = Worker {
            key,
            name: group.name,
            matriculas: group.matriculas.into_iter().collect(),
            employments: group.employments,
            months: group
                .months
                .iter()
                .map(|(period, figures)| Month {
                    period: period.clone(),
                    figures: Some(figures.clone()),
                    pending: pending.is_some_and(|set| set.contains(period)),
                })
                .chain(
                    pending
                        .into_iter()
                        .flatten()
                        .filter(|period| !group.months.contains_key(*period))
                        .map(|period| Month {
                            period: period.clone(),
                            figures: None,
                            pending: true,
                        }),
                )
                .collect(),
            rubrics,
            percentage: percentage(totals.as_ref(), rate(query))?,
            average: totals
                .as_ref()
                .map(|figures| average(figures, divisor, partial))
                .transpose()?,
            rubric_averages,
            totals,
            unresolved_identity: group.unresolved,
            pending: pending.is_some(),
            unclassified: group.unclassified,
        };
        let wants_detail = query.worker.as_ref() == Some(&worker.key);
        if wants_detail || !paginate {
            let lines: Vec<_> = group.detail.into_values().collect();
            if wants_detail {
                detail = Some(Detail {
                    worker: complete_months(worker.clone(), &periods),
                    lines: lines.clone(),
                    sources: Vec::new(),
                    more_sources: false,
                });
            }
            if !paginate {
                worker_lines.insert(worker.key.clone(), lines);
            }
        }
        workers.push(worker);
    }
    workers.sort_by_cached_key(|worker| {
        let sorted = match query.sort {
            Sort::Name => None,
            Sort::Value => worker.totals.as_ref().map(|f| std::cmp::Reverse(f.value)),
            Sort::Hours => worker.totals.as_ref().map(|f| std::cmp::Reverse(f.hours)),
        };
        (
            worker.totals.is_none(),
            sorted,
            worker.name.is_none(),
            worker.name.as_deref().map(str::to_lowercase),
            worker.key.clone(),
        )
    });
    let worker_count = workers.len();
    let workers_with_remuneration = workers
        .iter()
        .filter(|worker| worker.totals.is_some())
        .count();
    let workers_with_value = workers
        .iter()
        .filter(|worker| worker.totals.as_ref().is_some_and(|f| !f.value.is_zero()))
        .count();
    let page_count = if paginate {
        worker_count.div_ceil(PAGE_SIZE).max(1)
    } else {
        1
    };
    let page = query.page.max(1).min(page_count);
    let totals = figures_over(totals_by_month.values())?;
    let rubric_averages = totals_by_rubric
        .iter()
        .map(|(&index, figures)| Ok((index, average(figures, divisor, provisional)?)))
        .collect::<Result<_>>()?;
    Ok(CompleteReport {
        worker_lines,
        summary: Report {
            company: input.company,
            workers: workers
                .into_iter()
                .skip((page - 1) * PAGE_SIZE)
                .take(if paginate { PAGE_SIZE } else { worker_count })
                .map(|worker| complete_months(worker, &periods))
                .collect(),
            monthly_totals: month_rows(&periods, &totals_by_month, Some(&pending_company_periods)),
            rubric_totals: totals_by_rubric,
            periods,
            columns,
            percentage: percentage(totals.as_ref(), rate(query))?,
            average: totals
                .as_ref()
                .map(|figures| average(figures, divisor, provisional))
                .transpose()?,
            average_method: query.average_method,
            monthly_divisor: divisor,
            rubric_averages,
            catalogs: input.catalogs,
            unclassified,
            totals,
            worker_count,
            page,
            page_count,
            workers_with_remuneration,
            workers_with_value,
            pending_company,
            detail,
        },
    })
}

fn complete_months(mut worker: Worker, periods: &[String]) -> Worker {
    let mut sparse: BTreeMap<_, _> = std::mem::take(&mut worker.months)
        .into_iter()
        .map(|month| (month.period.clone(), month))
        .collect();
    worker.months = periods
        .iter()
        .map(|period| {
            sparse.remove(period).unwrap_or_else(|| Month {
                period: period.clone(),
                ..Month::default()
            })
        })
        .collect();
    worker
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Status;

    fn dataset() -> Dataset {
        let mut registrations = Vec::new();
        let mut remuneration = Vec::new();
        for i in 1..=31_i64 {
            let cpf = format!("{i:011}");
            registrations.push(Registration {
                cpf: cpf.clone(),
                name: Some(format!("Pessoa fictícia {i:02}")),
                employment: Employment {
                    id: i,
                    matricula: Some(format!("{i:03}")),
                    admission: None,
                    termination: None,
                    status: Status::Terminated,
                },
            });
            if i != 31 {
                remuneration.push(Remuneration {
                    cpf,
                    name: None,
                    relationship: Some(i),
                    source_group: None,
                    matricula: Some(format!("{i:03}")),
                    period: "2028-02".into(),
                    code: "42".into(),
                    table: "A".into(),
                    quantity: Some(Decimal::new(25, 2)),
                    missing_quantity: false,
                    amount: if i == 30 {
                        Decimal::ZERO
                    } else {
                        Decimal::new(101, 2)
                    },
                });
            }
        }
        Dataset {
            company: CompanyOption {
                id: 1,
                name: "Empresa fictícia".into(),
            },
            catalogs: Vec::new(),
            registrations,
            remuneration,
            rules: Vec::new(),
            pending: Vec::new(),
        }
    }

    #[test]
    fn monthly_grand_totals_include_every_page_and_preserve_missing_data() {
        let periods: Vec<String> = vec!["2028-02".into(), "2028-03".into()];
        let mut query = Query {
            first: periods[0].clone(),
            last: periods[1].clone(),
            reference_profile: true,
            coverage: CoverageFilter::All,
            ..Default::default()
        };
        let first = calculate(&query, periods.clone(), dataset()).unwrap();
        query.page = 2;
        let second = calculate(&query, periods.clone(), dataset()).unwrap();
        assert_eq!((first.workers.len(), second.workers.len()), (25, 6));
        assert_eq!(second.worker_count, 31);
        assert_eq!(first.totals, second.totals);
        assert_eq!(first.average, second.average);
        assert_eq!(first.rubric_averages, second.rubric_averages);
        assert!(second.average.as_ref().unwrap().provisional);
        assert_eq!(second.workers_with_value, 29);
        assert_eq!(second.workers_with_remuneration, 30);
        assert!(second.workers.last().unwrap().totals.is_none());
        assert!(second.workers[4].months[1].figures.is_none());
        assert_eq!(second.totals.as_ref().unwrap().value, Decimal::new(2929, 2));
        assert_eq!(second.totals.as_ref().unwrap().hours, Decimal::new(750, 2));
        assert_eq!(
            second.percentage.unwrap().additional,
            Decimal::new(131805, 5)
        );
        let all = calculate_all(&query, periods, dataset()).unwrap();
        assert_eq!(all.summary.workers.len(), 31);
        assert_eq!(
            all.worker_lines
                .values()
                .filter(|lines| !lines.is_empty())
                .count(),
            30
        );
    }

    #[test]
    fn divisor_includes_both_endpoints_in_the_report_and_validates_calendar_bounds() {
        for method in [AverageMethod::Elapsed, AverageMethod::Inclusive] {
            assert_eq!(monthly_divisor("2026-09", "2026-09", method).unwrap(), 1);
            assert!(monthly_divisor("2026-10", "2026-09", method).is_err());
            assert!(monthly_divisor("2026-00", "2026-09", method).is_err());
            assert!(monthly_divisor("0000-12", "2026-09", method).is_err());
        }
        assert_eq!(
            monthly_divisor("2025-12", "2026-09", AverageMethod::Elapsed).unwrap(),
            9
        );
        assert_eq!(
            monthly_divisor("2025-12", "2026-09", AverageMethod::Inclusive).unwrap(),
            10
        );
        let query = Query {
            first: "2028-02".into(),
            last: "2028-03".into(),
            average_method: AverageMethod::Inclusive,
            reference_profile: true,
            ..Default::default()
        };
        let result = calculate(
            &query,
            vec![query.first.clone(), query.last.clone()],
            dataset(),
        )
        .unwrap();
        assert_eq!(result.monthly_divisor, 2);
        assert_eq!(result.average.unwrap().value, Decimal::new(14645, 3));
        assert_eq!(result.percentage.unwrap().base, Decimal::new(2929, 2));
    }

    #[test]
    fn employer_rubric_codes_require_configuration_or_an_explicit_override() {
        let periods = vec!["2028-02".into()];
        let mut query = Query {
            first: "2028-02".into(),
            last: "2028-02".into(),
            ..Default::default()
        };
        let unclassified = calculate(&query, periods.clone(), dataset()).unwrap();
        assert!(unclassified.columns[0].unclassified);
        assert!(unclassified.percentage.is_none());
        assert_eq!(unclassified.totals.unwrap().value, Decimal::ZERO);
        query.overtime = OvertimeFilter::Zero;
        assert_eq!(
            calculate(&query, periods.clone(), dataset())
                .unwrap()
                .worker_count,
            0
        );
        query.overrides = vec![Inclusion {
            rubric: RubricKey {
                code: "42".into(),
                table: Some("A".into()),
            },
            include_value: Some(true),
            count_hours: None,
        }];
        assert_eq!(
            calculate(&query, periods.clone(), dataset())
                .unwrap()
                .worker_count,
            0
        );
        query.overrides[0].count_hours = Some(false);
        let confirmed = calculate(&query, periods, dataset()).unwrap();
        assert_eq!(confirmed.worker_count, 1);
        assert_eq!(confirmed.totals.unwrap(), Figures::default());
    }
}

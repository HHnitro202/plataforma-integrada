use super::*;
use crate::payroll::{add, additional, included, REFERENCE_PROFILE};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

pub struct Registration {
    pub cpf: String,
    pub name: Option<String>,
    pub employment: Employment,
}

#[derive(Clone)]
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
    pub natures: BTreeSet<String>,
    pub nature_missing: bool,
}

#[derive(Serialize)]
pub struct Rule {
    pub key: RubricKey,
    pub first: String,
    pub last: Option<String>,
    pub description: String,
    pub include_value: Option<bool>,
    pub count_hours: Option<bool>,
    pub company_exception: bool,
    pub nature: Option<String>,
    pub provenance: Option<RuleProvenance>,
}

pub struct Pending {
    pub cpf: Option<String>,
    pub name: Option<String>,
    pub period: String,
}

pub struct Dataset {
    pub company: CompanyOption,
    pub company_periods: Vec<String>,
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
    paid_relationships: BTreeMap<String, BTreeSet<i64>>,
    rubrics: BTreeMap<RubricKey, Figures>,
    detail: BTreeMap<(String, RubricKey), DetailLine>,
    unresolved: bool,
    reviews: BTreeSet<(RubricKey, RubricReview, String)>,
}

impl Figures {
    pub(crate) fn selected(
        amount: Decimal,
        quantity: Option<Decimal>,
        missing_quantity: bool,
        flags: &Rubric,
    ) -> Self {
        Self {
            hours: included(quantity.unwrap_or_default(), flags.count_hours),
            value: included(amount, flags.include_value),
            incomplete_hours: flags.count_hours && missing_quantity,
        }
    }

    pub(crate) fn accumulate(&mut self, other: &Self) -> Result<()> {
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

pub(crate) struct Rules<'a> {
    rules: BTreeMap<&'a RubricKey, Vec<&'a Rule>>,
    overrides: BTreeMap<&'a RubricKey, &'a Inclusion>,
    reference: bool,
    confirmed_periods: BTreeSet<&'a str>,
}

impl<'a> Rules<'a> {
    pub(crate) fn new(query: &'a Query, available: &'a [Rule], periods: &'a [String]) -> Self {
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
            confirmed_periods: periods
                .iter()
                .map(String::as_str)
                .filter(|period| {
                    available.iter().any(|rule| {
                        applies(rule, period)
                            && rule.include_value.is_some()
                            && rule.count_hours.is_some()
                    })
                })
                .collect(),
        }
    }

    pub(crate) fn assess_observed(
        &self,
        key: &RubricKey,
        period: &str,
        codes: BTreeSet<String>,
        missing: bool,
    ) -> (Rubric, Option<RubricReview>, RubricKey, Option<&'a Rule>) {
        self.assess(key, period, Some(&NatureEvidence { codes, missing }))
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
        self.assess(key, period, None).0
    }

    fn assess(
        &self,
        key: &RubricKey,
        period: &str,
        evidence: Option<&NatureEvidence>,
    ) -> (Rubric, Option<RubricReview>, RubricKey, Option<&'a Rule>) {
        let wildcard = RubricKey {
            code: key.code.clone(),
            table: None,
        };
        let lookup = |key: &RubricKey| {
            let mut matching = self
                .rules
                .get(key)
                .into_iter()
                .flatten()
                .copied()
                .filter(|rule| applies(rule, period));
            let first = matching.next();
            let conflict = first.is_some_and(|first| {
                matching.any(|other| {
                    first.company_exception == other.company_exception && first.first == other.first
                })
            });
            (first, conflict)
        };
        let (matching, definition_conflict) = if self.reference {
            (None, false)
        } else {
            let exact = lookup(key);
            let generic = lookup(&wildcard);
            if exact.0.is_none()
                || (generic.0.is_some_and(|rule| rule.company_exception)
                    && exact.0.is_some_and(|rule| !rule.company_exception))
            {
                generic
            } else {
                exact
            }
        };
        let reference = self
            .reference
            .then(|| REFERENCE_PROFILE.iter().find(|rule| rule.code == key.code))
            .flatten();
        let description = reference
            .map(|r| r.description)
            .or_else(|| matching.map(|rule| rule.description.as_str()))
            .unwrap_or("Sem classificação");
        let mut include_value = reference
            .map(|r| r.include_value)
            .or_else(|| matching.and_then(|r| r.include_value));
        let mut count_hours = reference
            .map(|r| r.count_hours)
            .or_else(|| matching.and_then(|r| r.count_hours));
        let overrides = self.overrides.get(key);
        if let Some(flags) = overrides {
            include_value = flags.include_value.or(include_value);
            count_hours = flags.count_hours.or(count_hours);
        }
        let complete = include_value.zip(count_hours);
        let history = || {
            [key, &wildcard].iter().any(|key| {
                self.rules.get(*key).is_some_and(|versions| {
                    versions
                        .iter()
                        .any(|rule| rule.include_value.is_some() || rule.count_hours.is_some())
                })
            })
        };
        let mut reason = None;
        let scope = match complete {
            Some((false, false)) => RubricScope::Excluded,
            Some(_)
                if self.reference
                    || overrides
                        .is_some_and(|r| r.include_value.is_some() && r.count_hours.is_some()) =>
            {
                RubricScope::Included
            }
            decision => {
                let confirmed = self.confirmed_periods.contains(period);
                reason = if definition_conflict {
                    Some(RubricReview::ConflictingDefinition)
                } else if evidence
                    .is_some_and(|e| e.conflicts(matching.and_then(|rule| rule.nature.as_deref())))
                {
                    Some(RubricReview::ConflictingNature)
                } else if decision.is_some() {
                    None
                } else if !confirmed && matching.is_none() {
                    Some(RubricReview::MissingProfile)
                } else if include_value.is_some() || count_hours.is_some() || history() {
                    Some(if matching.is_none() {
                        RubricReview::MissingDefinition
                    } else {
                        RubricReview::MissingRule
                    })
                } else {
                    match evidence.and_then(NatureEvidence::scope) {
                        Some(false) if confirmed => None,
                        Some(true) => Some(if matching.is_some() {
                            RubricReview::MissingRule
                        } else {
                            RubricReview::PotentiallyRelevant
                        }),
                        _ => Some(if !confirmed {
                            RubricReview::MissingProfile
                        } else {
                            RubricReview::MissingNature
                        }),
                    }
                };
                match (reason, decision) {
                    (Some(_), _) => RubricScope::NeedsReview,
                    (None, Some(_)) => RubricScope::Included,
                    (None, None) => RubricScope::OutsideScope,
                }
            }
        };
        (
            Rubric {
                key: key.clone(),
                description: description.into(),
                include_value: include_value.unwrap_or(false),
                count_hours: count_hours.unwrap_or(false),
                unclassified: reason.is_some(),
                mixed: false,
                scope,
            },
            reason,
            if overrides.is_some() {
                key.clone()
            } else {
                matching.map_or_else(|| key.clone(), |rule| rule.key.clone())
            },
            matching,
        )
    }
}

fn applies(rule: &Rule, period: &str) -> bool {
    rule.first.as_str() <= period && rule.last.as_deref().is_none_or(|last| period <= last)
}

#[derive(Default)]
struct NatureEvidence {
    codes: BTreeSet<String>,
    missing: bool,
}

impl NatureEvidence {
    fn conflicts(&self, defined: Option<&str>) -> bool {
        self.codes.len() > 1
            || defined.is_some_and(|nature| self.codes.iter().any(|observed| observed != nature))
    }

    fn scope(&self) -> Option<bool> {
        if self.missing || self.codes.len() != 1 {
            return None;
        }
        // eSocial Table 03. Leave unreviewed nature codes unknown instead of
        // assuming that every unmapped code is outside the overtime calculation.
        match self.codes.first()?.as_str() {
            "1002" | "1003" | "1004" | "1011" | "1012" | "1205" => Some(true),
            "1000" | "1015" | "1016" | "1017" | "1023" | "1050" | "1202" | "1203" | "1206"
            | "1211" | "1409" | "1623" | "3501" | "5005" | "9201" | "9203" | "9205" | "9209"
            | "9253" | "9908" => Some(false),
            _ => None,
        }
    }
}

pub fn effective_rate(query: &Query) -> Option<Decimal> {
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
            coverage: if known.contains_key(period) {
                MonthCoverage::Effective
            } else {
                MonthCoverage::Unknown
            },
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
    pub configured_rubrics: BTreeMap<String, Vec<Rubric>>,
    pub rate: Option<Decimal>,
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
    let rules = Rules::new(query, &input.rules, &periods);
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

    let matches_line = |row: &Remuneration| {
        row.period >= query.first
            && row.period <= query.last
            && matches_worker(
                query,
                &row.cpf,
                row.name.as_deref(),
                row.matricula.as_deref(),
            )
            && (query.status.is_none()
                || row
                    .relationship
                    .is_some_and(|id| eligible_relationships.contains(&id)))
    };
    let mut evidence = BTreeMap::<_, NatureEvidence>::new();
    if !query.reference_profile {
        for row in input.remuneration.iter().filter(|row| matches_line(row)) {
            if let Some(key) = rules.observed_key(row) {
                let nature = evidence.entry((key, row.period.clone())).or_default();
                nature.codes.extend(row.natures.iter().cloned());
                nature.missing |= row.nature_missing;
            }
        }
    }
    let mut columns = BTreeSet::new();
    let mut observed_flags = BTreeMap::new();
    for row in input.remuneration.into_iter().filter(matches_line) {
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
        if let Some(id) = row.relationship {
            group
                .paid_relationships
                .entry(row.period.clone())
                .or_default()
                .insert(id);
        }
        let month = group.months.entry(row.period.clone()).or_default();
        let Some(rubric) = rubric else { continue };
        let key = (rubric.clone(), row.period.clone());
        let (flags, reason, effective_rule, _) = observed_flags
            .entry(key.clone())
            .or_insert_with(|| rules.assess(&rubric, &row.period, evidence.get(&key)));
        if let Some(reason) = reason {
            group
                .reviews
                .insert((rubric.clone(), *reason, row.period.clone()));
        }
        let in_scope = flags.scope != RubricScope::OutsideScope;
        if in_scope {
            columns.insert(rubric.clone());
        }
        let figures = Figures::selected(row.amount, row.quantity, row.missing_quantity, flags);
        month.accumulate(&figures)?;
        if in_scope {
            group
                .rubrics
                .entry(rubric.clone())
                .or_default()
                .accumulate(&figures)?;
        }
        if keep_detail {
            let line = group
                .detail
                .entry((row.period.clone(), rubric.clone()))
                .or_insert(DetailLine {
                    period: row.period,
                    rubric,
                    effective_rule: Some(effective_rule.clone()),
                    description: flags.description.clone(),
                    raw_quantity: None,
                    raw_value: Decimal::ZERO,
                    missing_quantity: false,
                    include_value: flags.include_value,
                    count_hours: flags.count_hours,
                    unclassified: flags.unclassified,
                    scope: flags.scope,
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
                && (rule.include_value.is_some() || rule.count_hours.is_some())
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
            let mut applicable = periods.iter().rev().filter_map(|period| {
                observed_flags
                    .get(&(key.clone(), period.clone()))
                    .map(|item| &item.0)
            });
            let mut final_flags = match applicable.next() {
                Some(flags) => {
                    let mut summary = flags.clone();
                    for observed in applicable {
                        summary.mixed |= observed.include_value != flags.include_value
                            || observed.count_hours != flags.count_hours
                            || observed.scope != flags.scope;
                        summary.unclassified |= observed.unclassified;
                    }
                    summary
                }
                None => rules.resolve(key, &query.last),
            };
            if final_flags.unclassified {
                final_flags.scope = RubricScope::NeedsReview;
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
    let mut coverage = CoverageSummary::default();
    let mut reviews = BTreeMap::<_, BTreeSet<_>>::new();
    for (key, group) in groups {
        let totals = figures_over(group.months.values())?;
        let pending = pending_by_cpf.get(&key.cpf);
        let unclassified = !group.reviews.is_empty();
        if !include_group(query, totals.as_ref(), pending.is_some(), unclassified) {
            continue;
        }
        for (rubric, reason, period) in &group.reviews {
            reviews
                .entry((rubric.clone(), *reason))
                .or_default()
                .insert(period.clone());
        }
        let months = worker_months(&periods, &group, pending);
        let mut partial = unclassified || pending.is_some();
        for month in &months {
            if month.pending {
                continue;
            }
            match month.coverage {
                MonthCoverage::ExpectedMissing => {
                    coverage.expected_missing += 1;
                    partial = true;
                }
                MonthCoverage::Unknown => {
                    coverage.unknown += 1;
                    partial = true;
                }
                _ => {}
            }
        }
        coverage.missing_quantities |= totals.as_ref().is_some_and(|f| f.incomplete_hours);
        provisional |= partial;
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
        let rubric_averages = rubrics
            .iter()
            .map(|(&index, figures)| Ok((index, average(figures, divisor, partial)?)))
            .collect::<Result<_>>()?;
        let worker = Worker {
            key,
            name: group.name,
            matriculas: group.matriculas.into_iter().collect(),
            employments: group.employments,
            months,
            rubrics,
            percentage: percentage(totals.as_ref(), effective_rate(query))?,
            average: totals
                .as_ref()
                .map(|figures| average(figures, divisor, partial))
                .transpose()?,
            rubric_averages,
            totals,
            unresolved_identity: group.unresolved,
            pending: pending.is_some(),
            unclassified,
        };
        let wants_detail = query.worker.as_ref() == Some(&worker.key);
        if wants_detail || !paginate {
            let lines: Vec<_> = group.detail.into_values().collect();
            if wants_detail {
                detail = Some(Detail {
                    worker: worker.clone(),
                    lines: lines.clone(),
                    sources: Vec::new(),
                    more_sources: false,
                    profile_months: profile_months(&rules, &worker.months, &lines)?,
                    original_items: Vec::new(),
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
    let configured_rubrics = if paginate {
        BTreeMap::new()
    } else {
        periods
            .iter()
            .map(|period| {
                let rubrics = configured_keys(&rules, period)
                    .iter()
                    .filter_map(|key| {
                        let (rubric, _, effective_key, _) = rules.assess(key, period, None);
                        (&effective_key == key).then_some(rubric)
                    })
                    .collect();
                (period.clone(), rubrics)
            })
            .collect()
    };
    Ok(CompleteReport {
        worker_lines,
        configured_rubrics,
        rate: effective_rate(query),
        summary: Report {
            company: input.company,
            company_periods: input.company_periods,
            workers: workers
                .into_iter()
                .skip((page - 1) * PAGE_SIZE)
                .take(if paginate { PAGE_SIZE } else { worker_count })
                .collect(),
            monthly_totals: month_rows(&periods, &totals_by_month, Some(&pending_company_periods)),
            rubric_totals: totals_by_rubric,
            periods,
            columns,
            percentage: percentage(totals.as_ref(), effective_rate(query))?,
            average: totals
                .as_ref()
                .map(|figures| average(figures, divisor, provisional))
                .transpose()?,
            average_method: query.average_method,
            monthly_divisor: divisor,
            rubric_averages,
            catalogs: input.catalogs,
            unclassified: !reviews.is_empty(),
            classification_issues: reviews
                .into_iter()
                .map(|((key, reason), periods)| ClassificationIssue {
                    key,
                    reason,
                    periods: periods.into_iter().collect(),
                })
                .collect(),
            coverage,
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

fn configured_keys(rules: &Rules<'_>, period: &str) -> Vec<RubricKey> {
    if rules.reference {
        return REFERENCE_PROFILE
            .iter()
            .map(|rule| RubricKey {
                code: rule.code.into(),
                table: None,
            })
            .collect();
    }
    rules
        .rules
        .iter()
        .filter_map(|(&key, versions)| {
            versions
                .iter()
                .any(|rule| {
                    applies(rule, period)
                        && (rule.include_value.is_some() || rule.count_hours.is_some())
                })
                .then_some(key.clone())
        })
        .chain(rules.overrides.keys().map(|&key| key.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn profile_months(
    rules: &Rules<'_>,
    months: &[Month],
    lines: &[DetailLine],
) -> Result<Vec<ProfileMonth>> {
    let mut lines_by_period = BTreeMap::<_, Vec<_>>::new();
    for line in lines {
        lines_by_period
            .entry(line.period.as_str())
            .or_default()
            .push(line);
    }
    months
        .iter()
        .map(|month| {
            let period = month.period.as_str();
            let keys = configured_keys(rules, period);
            let mut rubrics: BTreeMap<_, _> = keys
                .into_iter()
                .map(|key| {
                    let flags = rules.resolve(&key, period);
                    let line = ProfileLine {
                        rubric: key.clone(),
                        description: flags.description,
                        include_value: flags.include_value,
                        count_hours: flags.count_hours,
                        present: false,
                        figures: month.figures.as_ref().map(|_| Figures::default()),
                    };
                    (key, line)
                })
                .collect();
            for line in lines_by_period.get(period).into_iter().flatten() {
                let key = if rubrics.contains_key(&line.rubric) {
                    line.rubric.clone()
                } else {
                    RubricKey {
                        code: line.rubric.code.clone(),
                        table: None,
                    }
                };
                if let Some(target) = rubrics.get_mut(&key) {
                    target.present = true;
                    target
                        .figures
                        .get_or_insert_with(Figures::default)
                        .accumulate(&line.figures)?;
                }
            }
            let rubrics = if rules.reference {
                REFERENCE_PROFILE
                    .iter()
                    .filter_map(|rule| {
                        rubrics.remove(&RubricKey {
                            code: rule.code.into(),
                            table: None,
                        })
                    })
                    .collect()
            } else {
                rubrics.into_values().collect()
            };
            Ok(ProfileMonth {
                period: period.into(),
                rubrics,
            })
        })
        .collect()
}

fn worker_months(
    periods: &[String],
    group: &Group,
    pending: Option<&BTreeSet<String>>,
) -> Vec<Month> {
    periods
        .iter()
        .map(|period| {
            let figures = group.months.get(period).cloned();
            let coverage = employment_coverage(group, period, figures.is_some());
            Month {
                period: period.clone(),
                figures,
                pending: pending.is_some_and(|set| set.contains(period)),
                coverage,
            }
        })
        .collect()
}

fn employment_coverage(group: &Group, period: &str, paid: bool) -> MonthCoverage {
    use MonthCoverage::*;
    let paid_ids = group.paid_relationships.get(period);
    let mut coverage = if paid { Effective } else { Unknown };
    let mut before = false;
    let mut after = false;
    let mut uncertain = group.employments.is_empty() || (group.unresolved && !paid);
    for employment in &group.employments {
        if paid_ids.is_some_and(|ids| ids.contains(&employment.id)) {
            continue;
        }
        let admission = employment.admission.as_deref().and_then(date_month);
        let termination = employment.termination.as_deref().and_then(date_month);
        if admission
            .zip(termination)
            .is_some_and(|(start, end)| start > end)
        {
            uncertain = true;
        } else if admission.is_some_and(|start| period < start) {
            before = true;
        } else if termination.is_some_and(|end| period > end) {
            after = true;
        } else if admission.is_none()
            || (termination.is_none() && employment.status == crate::registry::Status::Terminated)
        {
            uncertain = true;
        } else {
            coverage = ExpectedMissing;
        }
    }
    if coverage == ExpectedMissing || paid {
        return coverage;
    }
    if uncertain {
        return Unknown;
    }
    match (before, after) {
        (true, false) => BeforeAdmission,
        (false, true) => AfterTermination,
        (true, true) => BetweenRelationships,
        (false, false) => Unknown,
    }
}

fn date_month(date: &str) -> Option<&str> {
    date.get(..7)
        .filter(|period| crate::business::is_month(period))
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
                    natures: BTreeSet::new(),
                    nature_missing: true,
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
            company_periods: vec!["2028-02".into()],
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
        assert_eq!(Query::default().average_method, AverageMethod::Inclusive);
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
    fn worker_grid_distinguishes_absent_rubrics_from_absent_remuneration() {
        let periods: Vec<String> = vec!["2028-02".into(), "2028-03".into()];
        let input = dataset();
        let worker = WorkerKey {
            cpf: input.registrations[0].cpf.clone(),
            contract: None,
        };
        let query = Query {
            first: periods[0].clone(),
            last: periods[1].clone(),
            worker: Some(worker),
            reference_profile: true,
            ..Query::default()
        };
        let report = calculate(&query, periods, input).unwrap();
        let detail = report.detail.unwrap();
        let february = &detail.profile_months[0].rubrics;
        assert_eq!(february.len(), REFERENCE_PROFILE.len());
        assert!(february[0].present);
        assert!(!february[1].present);
        assert_eq!(february[1].figures, Some(Figures::default()));
        assert!(detail.profile_months[1]
            .rubrics
            .iter()
            .all(|line| !line.present && line.figures.is_none()));
        assert_eq!(report.company_periods, ["2028-02"]);
        assert_eq!(report.monthly_divisor, 2);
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

    #[test]
    fn confirmed_scope_ignores_base_pay_and_reports_unmapped_or_conflicting_evidence() {
        let mut input = dataset();
        input.registrations.truncate(1);
        input.remuneration.truncate(1);
        let base = &mut input.remuneration[0];
        base.natures = BTreeSet::from(["1003".into()]);
        base.nature_missing = false;
        let base = base.clone();
        input.rules = [
            ("42", true, true),
            ("EXCLUDED", false, false),
            ("CONFLICT", true, false),
        ]
        .into_iter()
        .map(|(code, include_value, count_hours)| Rule {
            key: RubricKey {
                code: code.into(),
                table: None,
            },
            first: "2028-02".into(),
            last: None,
            description: "Rubrica cadastrada".into(),
            include_value: Some(include_value),
            count_hours: Some(count_hours),
            company_exception: false,
            nature: Some("1003".into()),
            provenance: None,
        })
        .collect();
        for (code, nature) in [
            ("SALARY", Some("1000")),
            ("EXCLUDED", Some("1205")),
            ("CONFLICT", Some("1205")),
            ("REVIEW", Some("1012")),
            ("UNKNOWN", None),
        ] {
            input.remuneration.push(Remuneration {
                code: code.into(),
                natures: nature.into_iter().map(str::to_owned).collect(),
                nature_missing: nature.is_none(),
                ..base.clone()
            });
        }
        let query = Query {
            first: "2028-02".into(),
            last: "2028-02".into(),
            ..Query::default()
        };
        let report = calculate_all(&query, vec![query.first.clone()], input).unwrap();
        let rows = report.worker_lines.values().next().unwrap();
        assert_eq!(
            rows.iter()
                .find(|row| row.rubric.code == "SALARY")
                .unwrap()
                .scope,
            RubricScope::OutsideScope
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.rubric.code == "EXCLUDED")
                .unwrap()
                .scope,
            RubricScope::Excluded
        );
        assert!(!report
            .summary
            .columns
            .iter()
            .any(|rubric| rubric.key.code == "SALARY"));
        let issues: BTreeMap<_, _> = report
            .summary
            .classification_issues
            .iter()
            .map(|issue| (issue.key.code.as_str(), issue.reason))
            .collect();
        assert_eq!(
            issues,
            BTreeMap::from([
                ("CONFLICT", RubricReview::ConflictingNature),
                ("REVIEW", RubricReview::PotentiallyRelevant),
                ("UNKNOWN", RubricReview::MissingNature),
            ])
        );
        let totals = report.summary.totals.unwrap();
        assert_eq!(totals.value, base.amount * Decimal::TWO);
        assert_eq!(totals.hours, base.quantity.unwrap());
    }

    #[test]
    fn employment_dates_distinguish_covered_zero_and_missing_months_across_relationships() {
        let mut input = dataset();
        input.registrations.truncate(1);
        input.remuneration.truncate(1);
        let first = &mut input.registrations[0];
        first.employment.admission = Some("2028-02-12".into());
        first.employment.termination = Some("2028-02-29".into());
        let cpf = first.cpf.clone();
        input.registrations.push(Registration {
            cpf,
            name: None,
            employment: Employment {
                id: 32,
                matricula: Some("032".into()),
                admission: Some("2028-04-10".into()),
                termination: Some("2028-05-01".into()),
                status: Status::Terminated,
            },
        });
        let second = Remuneration {
            relationship: Some(32),
            matricula: Some("032".into()),
            period: "2028-04".into(),
            amount: Decimal::ZERO,
            quantity: Some(Decimal::ZERO),
            ..input.remuneration[0].clone()
        };
        input.remuneration.push(second.clone());
        let periods: Vec<_> = (1..=6).map(|month| format!("2028-{month:02}")).collect();
        let query = Query {
            first: periods[0].clone(),
            last: periods[5].clone(),
            reference_profile: true,
            ..Query::default()
        };
        // The selector uses current status only when explicitly supplied.
        let mut active = query.clone();
        active.status = Some(Status::Active);
        let selected = Dataset {
            company: input.company.clone(),
            company_periods: input.company_periods.clone(),
            catalogs: vec![],
            registrations: input
                .registrations
                .iter()
                .map(|row| Registration {
                    cpf: row.cpf.clone(),
                    name: None,
                    employment: row.employment.clone(),
                })
                .collect(),
            remuneration: input.remuneration.clone(),
            rules: vec![],
            pending: vec![],
        };
        assert_eq!(
            calculate(&active, periods.clone(), selected)
                .unwrap()
                .worker_count,
            0
        );

        input.remuneration.push(Remuneration {
            period: "2028-05".into(),
            ..second
        });
        let report = calculate(&query, periods, input).unwrap();
        let worker = &report.workers[0];
        assert_eq!(worker.employments.len(), 2);
        assert_eq!(
            worker
                .months
                .iter()
                .map(|month| month.coverage)
                .collect::<Vec<_>>(),
            [
                MonthCoverage::BeforeAdmission,
                MonthCoverage::Effective,
                MonthCoverage::BetweenRelationships,
                MonthCoverage::Effective,
                MonthCoverage::Effective,
                MonthCoverage::AfterTermination,
            ]
        );
        assert_eq!(worker.months[3].figures, Some(Figures::default()));
        assert!(!report.average.unwrap().provisional);
        assert_eq!(report.monthly_divisor, 6);
    }
}

//! Acceptance criteria supplied independently of every workbook under validation.
use super::{findings::Findings, model::Key};
use anyhow::{ensure, Context, Result};
use module_esocial::{
    business::{is_month, Authority},
    consultation::{AverageMethod, CoverageFilter, GroupBy, Inclusion, OvertimeFilter, Sort},
    model::Decimal,
    registry::Status,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The additional rate documented for the diagnostic reference profile when a
/// query leaves the percentage empty.
const REFERENCE_PROFILE_RATE: &str = "0.045";

// Serde fills a missing Option with None. An acceptance criterion must be written down.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    Option::deserialize(input)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecFile {
    company_name: String,
    employer: Employer,
    /// Rubric tables in which the configured codes may occur in the source.
    source_tables: BTreeSet<String>,
    /// Inclusion decisions, in the order of the reference workbook.
    rubrics: Vec<RubricSpec>,
    expected: ExpectedTotals,
    reference: ReferenceSpec,
    variants: BTreeMap<String, Variant>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Employer {
    pub kind: String,
    pub number: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RubricSpec {
    pub code: String,
    /// Empty when the rule applies to every source table.
    pub table: String,
    pub description: String,
    pub include_value: bool,
    pub count_hours: bool,
}

impl RubricSpec {
    pub fn key(&self) -> Key {
        Key {
            code: self.code.clone(),
            table: self.table.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpectedTotals {
    pub workers: usize,
    pub workers_with_value: usize,
    pub rows: usize,
    pub value: Decimal,
    pub hours: Decimal,
    pub additional: Decimal,
    pub final_amount: Decimal,
    /// Considered value and hours of selected workers, by matrícula.
    pub by_matricula: BTreeMap<String, ExpectedWorker>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpectedWorker {
    pub value: Decimal,
    pub hours: Decimal,
}

/// Reviewed representation differences of one reference file. They apply only
/// to the exact bytes named here and must match in kind and number.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReferenceSpec {
    pub sha256: String,
    pub zero_filled_absent_rows: usize,
    pub zero_filled_missing_quantities: usize,
    pub zero_filled_worker_months: usize,
    pub binary_noise_inputs: usize,
    pub matricula_labels: Vec<MatriculaLabel>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MatriculaLabel {
    pub sheet: usize,
    pub listed: BTreeSet<String>,
    pub source: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    query: ExpectedQuery,
    divisor: u32,
    /// Lines of "Catálogo e perfil vigentes", empty for the diagnostic profile.
    applied_catalogs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpectedQuery {
    pub company_id: i64,
    pub first: String,
    pub last: String,
    pub name: String,
    pub cpf: String,
    pub matricula: String,
    #[serde(deserialize_with = "present")]
    pub status: Option<Status>,
    pub group: GroupBy,
    pub coverage: CoverageFilter,
    pub overtime: OvertimeFilter,
    pub sort: Sort,
    pub reference_profile: bool,
    #[serde(deserialize_with = "present")]
    pub catalog_id: Option<i64>,
    #[serde(deserialize_with = "present")]
    pub profile_id: Option<i64>,
    pub average_method: AverageMethod,
    pub rate: Decimal,
    pub overrides: Vec<Inclusion>,
}

#[derive(Clone, Debug)]
pub(super) struct Spec {
    pub company_name: String,
    pub employer: Employer,
    pub source_tables: BTreeSet<String>,
    pub rubrics: Vec<RubricSpec>,
    pub expected: ExpectedTotals,
    pub reference: ReferenceSpec,
    pub query: ExpectedQuery,
    pub divisor: u32,
    pub applied_catalogs: Vec<String>,
    pub periods: Vec<String>,
}

/// Read every variant of a specification file.
pub(super) fn read(text: &str) -> Result<BTreeMap<String, Spec>> {
    let file: SpecFile =
        serde_json::from_str(text).context("Invalid or incomplete expected specification")?;
    ensure!(!file.variants.is_empty(), "Specification has no variants");
    ensure!(!file.source_tables.is_empty(), "Specify the source tables");
    let keys: BTreeSet<_> = file.rubrics.iter().map(RubricSpec::key).collect();
    ensure!(
        !keys.is_empty() && keys.len() == file.rubrics.len(),
        "Specify each rubric once"
    );
    for key in &keys {
        ensure!(
            key.table.is_empty()
                || (file.source_tables.contains(&key.table)
                    && !keys.contains(&Key {
                        code: key.code.clone(),
                        table: String::new()
                    })),
            "A rubric rule is ambiguous or names an unknown table"
        );
    }
    file.variants
        .into_iter()
        .map(|(name, variant)| {
            let query = variant.query;
            let periods = months(&query.first, &query.last)
                .with_context(|| format!("Variant {name} has an invalid period"))?;
            // The independent model covers the complete consultation by CPF.
            ensure!(
                query.company_id > 0
                    && query.name.is_empty()
                    && query.cpf.is_empty()
                    && query.matricula.is_empty()
                    && query.status.is_none()
                    && query.group == GroupBy::Person
                    && query.coverage == CoverageFilter::WithRemuneration
                    && query.overtime == OvertimeFilter::All
                    && query.overrides.is_empty(),
                "Variant {name} restricts the consultation in a way this validator cannot model"
            );
            ensure!(
                !query.rate.is_sign_negative() && query.rate <= Decimal::ONE && variant.divisor > 0,
                "Variant {name} has an invalid rate or divisor"
            );
            let spec = Spec {
                company_name: file.company_name.clone(),
                employer: file.employer.clone(),
                source_tables: file.source_tables.clone(),
                rubrics: file.rubrics.clone(),
                expected: file.expected.clone(),
                reference: file.reference.clone(),
                query,
                divisor: variant.divisor,
                applied_catalogs: variant.applied_catalogs,
                periods,
            };
            Ok((name, spec))
        })
        .collect()
}

/// Every competence of an interval, including both endpoints.
fn months(first: &str, last: &str) -> Result<Vec<String>> {
    ensure!(
        is_month(first) && is_month(last) && first <= last,
        "invalid interval"
    );
    let (mut year, mut month): (u32, u32) = (first[..4].parse()?, first[5..].parse()?);
    let mut periods = Vec::new();
    loop {
        let period = format!("{year:04}-{month:02}");
        let done = period == last;
        periods.push(period);
        if done {
            return Ok(periods);
        }
        ensure!(periods.len() < 60, "interval exceeds sixty competences");
        (year, month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
    }
}

impl Spec {
    pub fn authority(&self) -> Authority {
        Authority {
            kind: self.employer.kind.clone(),
            number: self.employer.number.clone(),
            environment: "1".into(),
        }
    }

    /// The query to submit when the validator produces the report itself.
    pub fn query(&self) -> Result<module_esocial::consultation::Query> {
        let mut value = self.canonical();
        value.insert("rate".into(), json!(self.query.rate));
        Ok(serde_json::from_value(Value::Object(value))?)
    }

    fn canonical(&self) -> Map<String, Value> {
        let query = &self.query;
        let value = json!({
            "company_id": query.company_id, "first": query.first, "last": query.last,
            "name": query.name, "cpf": query.cpf, "matricula": query.matricula,
            "status": query.status, "group": query.group, "coverage": query.coverage,
            "overtime": query.overtime, "sort": query.sort,
            "reference_profile": query.reference_profile, "catalog_id": query.catalog_id,
            "profile_id": query.profile_id, "average_method": query.average_method,
            "rate": query.rate.normalize().to_string(),
            "overrides": canonical_overrides(json!(query.overrides)),
            "page": 1, "worker": null,
        });
        match value {
            Value::Object(map) => map,
            _ => unreachable!("object literal"),
        }
    }

    /// Compare a complete embedded query, in both directions, after normalization.
    pub fn compare_query(&self, embedded: &str, findings: &mut Findings) {
        let Ok(Value::Object(mut actual)) = serde_json::from_str::<Value>(embedded) else {
            findings.fail("Embedded query is not a JSON object");
            return;
        };
        for field in ["name", "matricula", "cpf"] {
            if let Some(Value::String(text)) = actual.get_mut(field) {
                *text = text.trim().to_lowercase();
            }
        }
        let rate = match actual.get("rate") {
            Some(Value::String(text)) => Decimal::from_str_exact(text)
                .map(|rate| json!(rate.normalize().to_string()))
                .ok(),
            // The submitted form can leave the percentage empty. Only the
            // diagnostic profile then has a documented default.
            Some(Value::Null) if actual.get("reference_profile") == Some(&json!(true)) => {
                Some(json!(REFERENCE_PROFILE_RATE))
            }
            other => other.cloned(),
        };
        if let Some(rate) = rate {
            actual.insert("rate".into(), rate);
        }
        if let Some(overrides) = actual.remove("overrides") {
            actual.insert("overrides".into(), canonical_overrides(overrides));
        }
        let expected = self.canonical();
        for field in expected
            .keys()
            .chain(actual.keys())
            .collect::<BTreeSet<_>>()
        {
            if expected.get(field) != actual.get(field) {
                findings.fail(format!(
                    "Embedded query · {field} · expected {}, actual {}",
                    expected
                        .get(field)
                        .map_or("no field".into(), Value::to_string),
                    actual
                        .get(field)
                        .map_or("no field".into(), Value::to_string),
                ));
            }
        }
    }
}

fn canonical_overrides(value: Value) -> Value {
    match value {
        Value::Array(mut entries) => {
            entries.sort_by_key(|entry| entry["rubric"].to_string());
            Value::Array(entries)
        }
        other => other,
    }
}

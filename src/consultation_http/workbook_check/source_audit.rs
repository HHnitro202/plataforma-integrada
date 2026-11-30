//! Compare a complete retained source with the published employer scope.
use super::{Comparison, WorkerSheet};
use anyhow::{ensure, Context, Result};
use module_esocial::{
    business::{reconcile, Authority, BusinessDocument, Header, Kind},
    consultation::{CompanyOption, Dataset, Remuneration},
    ingestion::{index, Progress},
    model::Decimal,
    MAX_ARCHIVE_BYTES,
};
use serde_json::Value;
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

struct Event {
    ordinal: i64,
    declaration: BusinessDocument,
}

pub(super) struct Archive {
    sources: BTreeMap<String, Event>,
    effective: BTreeSet<String>,
    progress: Progress,
}

impl Event {
    fn source(&self) -> String {
        format!(
            "XML #{} · SHA-256 {} · receipt {}",
            self.ordinal,
            self.declaration.header.xml_hash,
            self.declaration
                .header
                .receipt
                .as_deref()
                .unwrap_or("absent")
        )
    }
}

impl Archive {
    pub(super) fn read(path: &Path) -> Result<Self> {
        let file = File::open(path).context("Cannot open retained source")?;
        let mut sources = BTreeMap::new();
        let scratch = tempfile::tempdir()?;
        let progress = index(file, MAX_ARCHIVE_BYTES, scratch.path(), |document, _| {
            if let Some(declaration) = document.business {
                sources.entry(document.xml_hash).or_insert(Event {
                    ordinal: document.ordinal,
                    declaration,
                });
            }
            Ok(())
        })?;
        ensure!(
            !sources.is_empty(),
            "Source has no recognized remuneration or exclusion events"
        );
        Ok(Self {
            sources,
            effective: BTreeSet::new(),
            progress,
        })
    }

    pub(super) async fn compare_publication(
        &mut self,
        pool: &PgPool,
        company: i64,
        check: &mut Comparison,
    ) -> Result<()> {
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let authorities: BTreeSet<_> = sqlx::query_as::<_, (String, String)>(
            "SELECT kind,number FROM core.company_identifiers WHERE company_id=$1",
        )
        .bind(company)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|(kind, number)| Authority {
            kind,
            number,
            environment: "1".into(),
        })
        .collect();
        self.sources.retain(|_, event| {
            event
                .declaration
                .header
                .authority
                .as_ref()
                .is_some_and(|id| authorities.contains(id))
        });
        ensure!(
            !self.sources.is_empty(),
            "Archive has no production events for the company"
        );
        let headers: Vec<Header> = self
            .sources
            .values()
            .map(|event| event.declaration.header.clone())
            .collect();
        let decisions = reconcile(&headers);
        self.effective = decisions
            .iter()
            .filter(|decision| decision.state == "effective")
            .map(|decision| decision.xml_hash.clone())
            .collect();
        let mut published: BTreeMap<_, _> = sqlx::query_as::<_, (String, Value)>(
            "SELECT e.xml_hash, jsonb_build_object('header',e.header,
                'scope',jsonb_build_array(e.employer_kind,e.employer_number,e.environment,
                                        e.competence,e.assessment,e.cpf,e.kind),
                'state',d.state,'reason',d.reason,'related_hash',d.related_hash)
             FROM esocial.remuneration_events e
             JOIN core.company_identifiers c ON (c.kind,c.number)=(e.employer_kind,e.employer_number)
             LEFT JOIN esocial.remuneration_decisions d USING(xml_hash)
             WHERE c.company_id=$1 AND e.environment='1'",
        ).bind(company).fetch_all(&mut *tx).await?.into_iter().collect();
        let mut items: BTreeMap<_, _> = sqlx::query_as::<_, (String, i32, Value)>(
            "SELECT i.xml_hash,i.ordinal,
                (to_jsonb(i)-'xml_hash'-'ordinal')
                  || jsonb_build_object('quantity',i.quantity::text,'amount',i.amount::text,'factor',i.factor::text)
             FROM esocial.remuneration_items i JOIN esocial.remuneration_events e USING(xml_hash)
             JOIN core.company_identifiers c ON (c.kind,c.number)=(e.employer_kind,e.employer_number)
             WHERE c.company_id=$1 AND e.environment='1'",
        ).bind(company).fetch_all(&mut *tx).await?
            .into_iter().map(|(hash, index, value)| ((hash,index),value)).collect();
        let mut projected: BTreeMap<_, _> = sqlx::query_as::<_, (String, i32, Value)>(
            "SELECT e.xml_hash,e.ordinal,
             jsonb_build_array(e.cpf,e.competence,e.period_kind,e.period,e.matricula,e.declaration_group,
                               e.code,e.rubric_table,e.quantity::text,e.amount::text,
                               CASE WHEN r.id IS NOT NULL THEN r.matricula END)
             FROM esocial.effective_remuneration e
             LEFT JOIN esocial.employment_relationships r ON r.id=e.relationship_id
             WHERE e.company_id=$1 AND e.environment='1'",
        ).bind(company).fetch_all(&mut *tx).await?
            .into_iter().map(|(hash, index, value)| ((hash,index),value)).collect();
        let mut item_count = 0;
        let mut effective_items = 0;
        for decision in decisions {
            let event = &self.sources[&decision.xml_hash];
            let header = &event.declaration.header;
            let authority = header.authority.as_ref().expect("filtered employer scope");
            let location = event.source();
            let expected = serde_json::json!({
                "header": header,
                "scope": [&serde_json::json!(authority.kind), &serde_json::json!(authority.number),
                    &serde_json::json!(authority.environment), &serde_json::json!(header.competence),
                    &serde_json::json!(header.assessment), &serde_json::json!(header.cpf),
                    &serde_json::json!(header.kind)],
                "state": decision.state,
                "reason": decision.reason,
                "related_hash": decision.related_hash,
            });
            let actual = published.remove(&decision.xml_hash);
            compare_fields(
                check,
                &location,
                &expected,
                actual.as_ref(),
                "published event",
            );
            for (index, line) in event.declaration.lines.iter().enumerate() {
                item_count += 1;
                let ordinal = index as i32 + 1;
                let key = (decision.xml_hash.clone(), ordinal);
                let location = format!(
                    "{location} · item #{ordinal} · matrícula {} · {} · {} / {}",
                    line.matricula.as_deref().unwrap_or("absent"),
                    line.period,
                    line.code,
                    line.rubric_table
                );
                let mut expected = serde_json::to_value(line)?;
                let actual = items.remove(&key).map(canonical_amounts);
                expected = canonical_amounts(expected);
                compare_fields(
                    check,
                    &location,
                    &expected,
                    actual.as_ref(),
                    "normalized item",
                );
                let actual = projected.remove(&key);
                if decision.state == "effective" {
                    effective_items += 1;
                    if let Some(mut actual) = actual {
                        let relationship_matricula = actual[10].take();
                        if let Some(matricula) = &line.matricula {
                            if !relationship_matricula.is_null()
                                && relationship_matricula.as_str() != Some(matricula)
                            {
                                check
                                    .differences
                                    .push(format!("{location} · relationship matrícula differs"));
                            }
                        }
                        for column in [8, 9] {
                            canonical_decimal(&mut actual[column]);
                        }
                        let expected = serde_json::json!([
                            header.cpf,
                            header.competence,
                            line.period_kind,
                            line.period,
                            line.matricula,
                            line.declaration_group,
                            line.code,
                            line.rubric_table,
                            line.quantity.map(|value| value.normalize().to_string()),
                            line.amount.normalize().to_string(),
                            null
                        ]);
                        if actual != expected {
                            check.differences.push(format!("{location} · effective projection · expected {expected}, actual {actual}"));
                        }
                    } else {
                        check
                            .differences
                            .push(format!("{location} · missing effective projection row"));
                    }
                } else if actual.is_some() {
                    check.differences.push(format!(
                        "{location} · non-effective XML item appears in projection"
                    ));
                }
            }
        }
        for (kind, extra) in [
            ("event", published.keys().cloned().collect::<Vec<_>>()),
            (
                "normalized item",
                items
                    .keys()
                    .map(|(hash, index)| format!("{hash}#{index}"))
                    .collect(),
            ),
            (
                "effective item",
                projected
                    .keys()
                    .map(|(hash, index)| format!("{hash}#{index}"))
                    .collect(),
            ),
        ] {
            for locator in extra {
                check.differences.push(format!(
                    "Published {kind} {locator} has no corresponding row in the supplied archive"
                ));
            }
        }
        tx.commit().await?;
        println!("Archive: {} XML documents, {} nested archives, {} production business candidates, {} effective events, {item_count} normalized items, {effective_items} effective items.",
                 self.progress.xml_documents,self.progress.nested_archives,self.sources.len(), self.effective.len());
        Ok(())
    }

    pub(super) fn dataset(&self, company: CompanyOption, periods: &[String]) -> Dataset {
        let mut remuneration = Vec::new();
        for hash in &self.effective {
            let event = &self.sources[hash].declaration;
            let Some((cpf, period)) = event
                .header
                .cpf
                .as_ref()
                .zip(event.header.competence.as_ref())
            else {
                continue;
            };
            if event.header.kind != Kind::Remuneration
                || event.header.assessment.as_deref() != Some("1")
                || !periods.contains(period)
            {
                continue;
            }
            for line in &event.lines {
                if line.period_kind != "monthly" || line.period != *period {
                    continue;
                }
                remuneration.push(Remuneration {
                    cpf: cpf.clone(),
                    name: None,
                    relationship: None,
                    source_group: None,
                    matricula: line.matricula.clone(),
                    period: line.period.clone(),
                    code: line.code.clone(),
                    table: line.rubric_table.clone(),
                    quantity: line.quantity,
                    amount: line.amount,
                    missing_quantity: line.quantity.is_none(),
                    nature_missing: line.natures.is_empty(),
                    natures: line.natures.clone(),
                });
            }
        }
        Dataset {
            company,
            company_periods: remuneration
                .iter()
                .map(|line| line.period.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            catalogs: Vec::new(),
            registrations: Vec::new(),
            rules: Vec::new(),
            remuneration,
            pending: Vec::new(),
        }
    }

    pub(super) fn context(&self, cpf: &str, period: &str, code: &str) -> Vec<String> {
        self.effective
            .iter()
            .filter_map(|hash| {
                let event = &self.sources[hash];
                let declaration = &event.declaration;
                (declaration.header.cpf.as_deref() == Some(cpf)
                    && declaration.header.competence.as_deref() == Some(period))
                .then_some(event)
            })
            .flat_map(|event| {
                event
                    .declaration
                    .lines
                    .iter()
                    .filter(move |line| line.period_kind == "monthly" && line.code == code)
                    .map(move |line| {
                        format!(
                            "{} · matrícula {} · table {}",
                            event.source(),
                            line.matricula.as_deref().unwrap_or("absent"),
                            line.rubric_table
                        )
                    })
            })
            .collect()
    }

    // The reference uses a CPF grid but still states the contributing matrículas.
    pub(super) fn compare_relationships(
        &self,
        expected: &BTreeMap<String, WorkerSheet>,
        archive: &Dataset,
        check: &mut Comparison,
    ) {
        let mut links: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for item in &archive.remuneration {
            if let Some(matricula) = item.matricula.as_deref() {
                links
                    .entry(item.cpf.as_str())
                    .or_default()
                    .insert(matricula);
            }
        }
        for (cpf, sheet) in expected {
            let actual = links.get(cpf.as_str()).cloned().unwrap_or_default();
            let listed: BTreeSet<_> = sheet.matriculas.iter().map(String::as_str).collect();
            if !listed.is_empty() && actual != listed {
                let missing: Vec<_> = listed.difference(&actual).copied().collect();
                let additional: Vec<_> = actual.difference(&listed).copied().collect();
                let message = format!(
                    "Original sheet {} · listed matrículas {listed:?} · source {actual:?}",
                    sheet.number
                );
                if missing.is_empty() {
                    check.representation.push(format!(
                        "{message} · additional source relationships {additional:?} · CPF grid remains the numerical comparison"
                    ));
                } else {
                    check.differences.push(format!(
                        "{message} · listed relationships missing from source"
                    ));
                }
            }
        }
    }
}

fn canonical_amounts(mut item: Value) -> Value {
    for field in ["quantity", "amount", "factor"] {
        canonical_decimal(&mut item[field]);
    }
    item
}

fn decimal(value: &Value) -> Option<Decimal> {
    Decimal::from_str_exact(value.as_str()?).ok()
}

fn canonical_decimal(value: &mut Value) {
    if let Some(decimal) = decimal(value) {
        *value = Value::String(decimal.normalize().to_string());
    }
}

fn compare_fields(
    check: &mut Comparison,
    location: &str,
    expected: &Value,
    actual: Option<&Value>,
    stage: &str,
) {
    let Some(actual) = actual else {
        check
            .differences
            .push(format!("{location} · missing {stage}"));
        return;
    };
    for (field, value) in expected.as_object().expect("audit records are objects") {
        if actual.get(field) != Some(value) {
            // Individual raw amounts, quantities, factors and metadata remain visible
            // in this local, opt-in audit. Nested headers can contain worker identity.
            let actual = actual.get(field).unwrap_or(&Value::Null);
            let delta = decimal(actual)
                .zip(decimal(value))
                .and_then(|(actual, expected)| actual.checked_sub(expected))
                .map(|value| format!(", difference {value}"))
                .unwrap_or_default();
            check.differences.push(format!(
                "{location} · {stage} {field} · expected {value}, actual {actual}{delta}"
            ));
        }
    }
}

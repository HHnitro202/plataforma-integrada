use super::{
    add,
    event::{Item, SelectedRemuneration},
    summarize, RubricRule,
};
use crate::model::Decimal;
use anyhow::{ensure, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub struct BulkItem {
    pub worker: String,
    pub period: String,
    pub code: String,
    pub rubric_table: String,
    pub quantity: Option<Decimal>,
    pub amount: Decimal,
    pub factor: Option<Decimal>,
}

#[derive(Serialize)]
pub struct BulkTotals {
    pub workers: usize,
    pub detail_rows: usize,
    pub detail_sha256: String,
    pub considered_hours: Decimal,
    pub considered_value: Decimal,
}

pub fn bulk_totals(
    roster: &BTreeSet<String>,
    periods: &[String],
    items: Vec<BulkItem>,
    rules: &[RubricRule],
) -> Result<BulkTotals> {
    let detail_rows = roster
        .len()
        .saturating_mul(periods.len())
        .saturating_mul(rules.len());
    ensure!(
        detail_rows <= 500_000,
        "bulk report exceeds the detail-row limit"
    );
    let mut groups = BTreeMap::<_, SelectedRemuneration>::new();
    for item in items {
        groups
            .entry((item.worker, item.period))
            .or_default()
            .items
            .push(Item {
                code: item.code,
                table: item.rubric_table,
                quantity: item.quantity,
                value: item.amount,
                factor: item.factor,
            });
    }
    let empty = SelectedRemuneration::default();
    let mut hours = Decimal::ZERO;
    let mut value = Decimal::ZERO;
    let mut digest = Sha256::new();
    for worker in roster {
        for period in periods {
            let group = groups
                .get(&(worker.clone(), period.clone()))
                .unwrap_or(&empty);
            for rule in rules {
                let line = summarize(*rule, group, &mut Vec::new())?;
                hours = add(hours, line.considered_hours)?;
                value = add(value, line.considered_value)?;
                // Stable reference-grid representation. Missing quantities remain
                // distinguishable inside the normalized business records.
                digest.update(format!(
                    "{worker}|{period}|{}|{}|{}|{}|{}\n",
                    line.code,
                    line.raw_quantity.unwrap_or_default().normalize(),
                    line.raw_value.normalize(),
                    line.considered_hours.normalize(),
                    line.considered_value.normalize()
                ));
            }
        }
    }
    Ok(BulkTotals {
        workers: roster.len(),
        detail_rows,
        detail_sha256: format!("{:x}", digest.finalize()),
        considered_hours: hours,
        considered_value: value,
    })
}

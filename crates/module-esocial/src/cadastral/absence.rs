//! Documentary S-2230 facts and conservative pairing of accepted boundaries.
use super::{optional_date, plain, required_date, Evidence};
use crate::ingestion::child;
use chrono::NaiveDate;
use roxmltree::Node;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Absence {
    pub processing_version: u16,
    pub layout: Option<String>,
    pub category: Option<String>,
    pub reason: Option<String>,
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    pub entitlement_start: Option<NaiveDate>,
    pub entitlement_end: Option<NaiveDate>,
}

pub(super) fn parse(
    node: Node<'_, '_>,
    worker: Option<Node<'_, '_>>,
    exclusion: bool,
    evidence: &mut Evidence,
) {
    let info = child(node, "infoAfastamento");
    let initial = info.and_then(|info| child(info, "iniAfastamento"));
    let final_group = info.and_then(|info| child(info, "fimAfastamento"));
    let entitlement = initial.and_then(|initial| child(initial, "perAquis"));
    let issue = &mut evidence.header.issue;
    let category = plain(worker, "codCateg", 3);
    let reason = plain(initial, "codMotAfast", 2);
    let start = initial.and_then(|node| required_date(Some(node), "dtIniAfast", issue));
    let end = final_group.and_then(|node| required_date(Some(node), "dtTermAfast", issue));
    let entitlement_start =
        entitlement.and_then(|node| required_date(Some(node), "dtInicio", issue));
    let entitlement_end = optional_date(entitlement, "dtFim", issue);
    if !exclusion {
        let guide = match (&evidence.matricula, &category) {
            (Some(matricula), _) => Some(format!("matricula:{matricula}")),
            (None, Some(category))
                if category.len() == 3 && category.bytes().all(|b| b.is_ascii_digit()) =>
            {
                Some(format!("categoria:{category}"))
            }
            _ => None,
        };
        if guide.is_none() {
            issue.get_or_insert_with(|| "absence_missing_relationship_identity".into());
        }
        evidence.header.guide = guide;
        if (initial.is_some()
            && reason.as_ref().is_none_or(|reason| {
                reason.len() != 2 || !reason.bytes().all(|b| b.is_ascii_digit())
            }))
            || (initial.is_none() && final_group.is_none())
            || start.zip(end).is_some_and(|(start, end)| end < start)
            || entitlement_start
                .zip(entitlement_end)
                .is_some_and(|(start, end)| end <= start)
        {
            issue.get_or_insert_with(|| "absence_invalid_evidence".into());
        }
        evidence.header.competence = if initial.is_some() {
            start.map(|date| {
                format!(
                    "{}:{date}",
                    if final_group.is_some() {
                        "interval"
                    } else {
                        "start"
                    }
                )
            })
        } else {
            end.map(|date| format!("end:{date}"))
        };
        evidence.effective_on = start.or(end);
    }
    evidence.absence = Some(Absence {
        processing_version: 1,
        layout: node.tag_name().namespace().map(str::to_owned),
        category,
        reason,
        start,
        end,
        entitlement_start,
        entitlement_end,
    });
}

#[derive(Debug, PartialEq, Eq)]
pub struct AbsencePeriod<'a> {
    pub start_document: &'a str,
    pub end_document: Option<&'a str>,
    pub start: NaiveDate,
    pub end: Option<NaiveDate>,
}

/// Input contains only effective facts for one exact authority and link.
pub fn reconcile_periods<'a>(
    events: &[&'a Evidence],
) -> (Vec<AbsencePeriod<'a>>, Vec<(&'a str, &'static str)>) {
    let mut boundaries: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let evidence = event.absence.as_ref()?;
            let date = evidence.start.or(evidence.end)?;
            Some((
                date,
                evidence.start.is_none(),
                event.header.xml_hash.as_str(),
                evidence,
            ))
        })
        .collect();
    boundaries.sort_unstable_by_key(|&(date, end_only, hash, _)| (date, end_only, hash));
    let mut periods: Vec<AbsencePeriod<'a>> = Vec::new();
    let mut issues = Vec::new();
    let mut open = Vec::<(NaiveDate, &'a str)>::new();
    let mut latest_end = None;
    let mut open_conflict = false;
    let mut boundaries = boundaries.into_iter().peekable();
    while let Some((date, end_only, hash, event)) = boundaries.next() {
        if end_only {
            let more_ends = boundaries.peek().is_some_and(|boundary| boundary.1);
            if open.len() == 1 && !open_conflict && !more_ends {
                let (start, start_document) = open[0];
                periods.push(AbsencePeriod {
                    start,
                    start_document,
                    end: Some(date),
                    end_document: Some(hash),
                });
                latest_end = Some(date);
            } else {
                let code = if open.is_empty() {
                    "absence_end_without_start"
                } else {
                    "absence_ambiguous_boundaries"
                };
                issues.push((hash, code));
                while let Some((_, _, hash, _)) = boundaries.next_if(|boundary| boundary.1) {
                    issues.push((hash, code));
                }
                issues.extend(open.iter().map(|&(_, start)| (start, code)));
            }
            open.clear();
            open_conflict = false;
            continue;
        }
        let overlaps = latest_end.is_some_and(|end| end >= date) || !open.is_empty();
        if overlaps {
            issues.push((hash, "absence_ambiguous_boundaries"));
            if !open.is_empty() {
                open_conflict = true;
            }
            while periods
                .last()
                .is_some_and(|prior| prior.end.is_some_and(|end| end >= date))
            {
                let prior = periods.pop().expect("overlapping period");
                issues.push((prior.start_document, "absence_ambiguous_boundaries"));
                if let Some(end) = prior.end_document {
                    issues.push((end, "absence_ambiguous_boundaries"));
                }
            }
        }
        if let Some(end) = event.end {
            latest_end = Some(latest_end.map_or(end, |previous: NaiveDate| previous.max(end)));
            if !overlaps {
                periods.push(AbsencePeriod {
                    start: date,
                    start_document: hash,
                    end: Some(end),
                    end_document: Some(hash),
                });
            }
        } else {
            open.push((date, hash));
            open_conflict |= overlaps;
        }
    }
    if open.len() == 1 && !open_conflict {
        let (start, start_document) = open[0];
        periods.push(AbsencePeriod {
            start,
            start_document,
            end: None,
            end_document: None,
        });
    } else {
        issues.extend(
            open.into_iter()
                .map(|(_, hash)| (hash, "absence_ambiguous_boundaries")),
        );
    }
    (periods, issues)
}

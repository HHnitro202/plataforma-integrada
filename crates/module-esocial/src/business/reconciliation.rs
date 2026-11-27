use super::{Authority, Header, Kind};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct Decision {
    pub xml_hash: String,
    pub state: &'static str,
    pub reason: Option<&'static str>,
    pub related_hash: Option<String>,
}

struct Graph<'a> {
    events: Vec<&'a Header>,
    canonical: Vec<bool>,
    bad: Vec<Option<&'static str>>,
    neighbors: Vec<Vec<usize>>,
    successors: Vec<Vec<usize>>,
    exclusions: Vec<Vec<usize>>,
    targets: Vec<Option<usize>>,
}

impl Graph<'_> {
    fn fail(&mut self, index: usize, issue: &'static str) {
        self.bad[index].get_or_insert(issue);
    }

    fn connect(&mut self, left: usize, right: usize) {
        self.neighbors[left].push(right);
        self.neighbors[right].push(left);
    }

    fn propagate_conflicts(&mut self) {
        let mut queue: VecDeque<_> = self
            .bad
            .iter()
            .enumerate()
            .filter_map(|(index, issue)| issue.is_some().then_some(index))
            .collect();
        while let Some(index) = queue.pop_front() {
            for &neighbor in &self.neighbors[index] {
                if self.bad[neighbor].is_none() {
                    self.bad[neighbor] = Some("conflicting_receipt_chain");
                    queue.push_back(neighbor);
                }
            }
        }
    }

    fn walk(&self, seeds: impl Iterator<Item = usize>) -> Vec<bool> {
        let mut queue: VecDeque<_> = seeds.collect();
        let mut visited = vec![false; self.events.len()];
        while let Some(i) = queue.pop_front() {
            if self.bad[i].is_some() || std::mem::replace(&mut visited[i], true) {
                continue;
            }
            queue.extend(self.successors[i].iter().copied());
        }
        visited
    }
}

pub fn reconcile(headers: &[Header]) -> Vec<Decision> {
    reconcile_with(headers, |event, original| match event.kind {
        Kind::Remuneration => event.scope().is_some() && event.scope() == original.scope(),
        Kind::Exclusion => {
            event
                .cpf
                .as_ref()
                .is_none_or(|cpf| original.cpf.as_ref() == Some(cpf))
                && event
                    .competence
                    .as_ref()
                    .is_none_or(|period| original.competence.as_ref() == Some(period))
                && event
                    .assessment
                    .as_ref()
                    .is_none_or(|assessment| original.assessment.as_ref() == Some(assessment))
        }
    })
}

// Both event families use the same receipt graph. The caller defines what
// fields a receipt reference must agree on for that family.
pub(crate) fn reconcile_with(
    headers: &[Header],
    compatible: impl Fn(&Header, &Header) -> bool,
) -> Vec<Decision> {
    let mut events: Vec<_> = headers.iter().collect();
    events.sort_unstable_by(|left, right| left.xml_hash.cmp(&right.xml_hash));
    let count = events.len();
    let mut result: Vec<_> = events
        .iter()
        .map(|event| Decision {
            xml_hash: event.xml_hash.clone(),
            state: "pending",
            reason: Some("unverified_receipt"),
            related_hash: None,
        })
        .collect();
    let mut graph = Graph {
        events,
        canonical: vec![false; count],
        bad: vec![None; count],
        neighbors: vec![Vec::new(); count],
        successors: vec![Vec::new(); count],
        exclusions: vec![Vec::new(); count],
        targets: vec![None; count],
    };

    // Idempotence is based on original event identity and its accepted receipt,
    // not on archive membership. Preserve distinct contested variants.
    let mut identities: BTreeMap<(&Authority, &str), Vec<usize>> = BTreeMap::new();
    for (index, event) in graph.events.iter().copied().enumerate() {
        if !event.accepted() {
            if event
                .response
                .as_deref()
                .and_then(|code| code.parse::<u16>().ok())
                .is_some_and(|code| (401..=411).contains(&code))
            {
                result[index].state = "rejected";
                result[index].reason = Some("rejected_by_esocial");
            } else if event.issue.is_some() {
                result[index].reason = Some("invalid_source_identity");
            }
            continue;
        }
        let Some(authority) = &event.authority else {
            result[index].reason = Some("invalid_source_identity");
            continue;
        };
        identities
            .entry((authority, &event.event_id))
            .or_default()
            .push(index);
    }
    let mut receipts: BTreeMap<(&Authority, &str), Vec<usize>> = BTreeMap::new();
    for ((authority, _), group) in identities {
        let mut versions = BTreeMap::new();
        let mut canon = Vec::new();
        for index in group {
            let event = graph.events[index];
            let key = (
                event.semantic_hash.as_str(),
                event.receipt.as_deref().unwrap(),
                event.issue.as_deref(),
            );
            if let Some(&first) = versions.get(&key) {
                result[index].state = "duplicate";
                result[index].reason = Some("same_event_and_receipt");
                let first: &Header = graph.events[first];
                result[index].related_hash = Some(first.xml_hash.clone());
            } else {
                versions.insert(key, index);
                canon.push(index);
                graph.canonical[index] = true;
                receipts
                    .entry((authority, event.receipt.as_deref().unwrap()))
                    .or_default()
                    .push(index);
                if event.issue.is_some() {
                    graph.fail(index, "invalid_accepted_event");
                }
            }
        }
        if canon.len() > 1 {
            for index in canon {
                graph.fail(index, "conflicting_event_identity");
            }
        }
    }
    for same in receipts.values().filter(|same| same.len() > 1) {
        for &index in same {
            graph.fail(index, "conflicting_receipt");
        }
    }

    for (index, entry) in result.iter_mut().enumerate() {
        if !graph.canonical[index] {
            continue;
        }
        let event = graph.events[index];
        let needs_target =
            event.kind == Kind::Exclusion || event.retification.as_deref() == Some("2");
        if !needs_target {
            if event.reference.is_some() {
                graph.fail(index, "original_references_receipt");
            }
            continue;
        }
        let target = event
            .reference
            .as_deref()
            .and_then(|receipt| receipts.get(&(event.authority.as_ref().unwrap(), receipt)));
        let Some(target) = target else {
            entry.reason = Some("missing_target_receipt");
            continue;
        };
        let &[prior] = target.as_slice() else {
            graph.fail(index, "ambiguous_target_receipt");
            continue;
        };
        graph.targets[index] = Some(prior);
        graph.connect(index, prior);
        let original = graph.events[prior];
        if original.kind != Kind::Remuneration || !compatible(event, original) || index == prior {
            graph.fail(index, "incompatible_receipt_scope");
            continue;
        }
        match event.kind {
            Kind::Remuneration => graph.successors[prior].push(index),
            Kind::Exclusion => graph.exclusions[prior].push(index),
        }
    }
    for index in 0..count {
        if graph.successors[index].len() > 1 {
            graph.fail(index, "competing_retifications");
        }
        if !graph.successors[index].is_empty() && !graph.exclusions[index].is_empty() {
            graph.fail(index, "exclusion_of_superseded_event");
        }
    }
    graph.propagate_conflicts();
    let originals = (0..count).filter(|&i| {
        graph.canonical[i]
            && graph.events[i].kind == Kind::Remuneration
            && graph.events[i].retification.as_deref() == Some("1")
    });
    let rooted = graph.walk(originals);
    let incomplete = graph.walk((0..count).filter(|&i| {
        graph.canonical[i]
            && graph.events[i].kind == Kind::Remuneration
            && graph.events[i].retification.as_deref() == Some("2")
            && graph.targets[i].is_none()
    }));
    for index in 0..count {
        if graph.canonical[index]
            && graph.events[index].kind == Kind::Remuneration
            && !rooted[index]
            && !incomplete[index]
            && graph.bad[index].is_none()
        {
            graph.fail(index, "cyclic_receipt_chain");
        }
    }
    graph.propagate_conflicts();

    let mut active = BTreeMap::<_, Vec<_>>::new();
    for (index, event) in graph.events.iter().copied().enumerate() {
        if rooted[index]
            && graph.bad[index].is_none()
            && graph.successors[index].is_empty()
            && graph.exclusions[index].is_empty()
        {
            if let Some(scope) = event.scope() {
                active
                    .entry((event.authority.as_ref().unwrap(), scope))
                    .or_default()
                    .push(index);
            }
        }
    }
    for group in active.into_values().filter(|group| group.len() > 1) {
        for index in group {
            graph.fail(index, "competing_effective_declarations");
        }
    }
    graph.propagate_conflicts();

    for (index, entry) in result.iter_mut().enumerate() {
        if !graph.canonical[index] {
            continue;
        }
        if let Some(issue) = graph.bad[index] {
            entry.state = "conflict";
            entry.reason = Some(issue);
            continue;
        }
        let event = graph.events[index];
        let related = match event.kind {
            Kind::Remuneration if rooted[index] => {
                if let Some(&replacement) = graph.successors[index].first() {
                    entry.state = "superseded";
                    Some(replacement)
                } else if let Some(&exclusion) = graph.exclusions[index].first() {
                    entry.state = "excluded";
                    Some(exclusion)
                } else {
                    entry.state = "effective";
                    graph.targets[index]
                }
            }
            Kind::Exclusion if graph.targets[index].is_some_and(|target| rooted[target]) => {
                entry.state = "exclusion_applied";
                graph.targets[index]
            }
            _ => {
                entry.reason = Some("missing_target_receipt");
                continue;
            }
        };
        entry.reason = None;
        entry.related_hash = related.map(|index| graph.events[index].xml_hash.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, receipt: &str, reference: Option<&str>) -> Header {
        Header {
            xml_hash: id.into(),
            semantic_hash: id.into(),
            kind: Kind::Remuneration,
            authority: Some(Authority {
                kind: "1".into(),
                number: "00000000".into(),
                environment: "1".into(),
            }),
            event_id: id.into(),
            receipt: Some(receipt.into()),
            reference: reference.map(str::to_owned),
            response: Some("201".into()),
            retification: Some(if reference.is_some() { "2" } else { "1" }.into()),
            cpf: Some("00000000000".into()),
            competence: Some("2026-01".into()),
            assessment: Some("1".into()),
            guide: None,
            issue: None,
        }
    }

    fn exclusion(target: &str) -> Header {
        let mut header = event("exclusion", "receipt-x", Some(target));
        header.kind = Kind::Exclusion;
        header.retification = None;
        header
    }

    fn state(results: &[Decision], id: &str) -> &'static str {
        results
            .iter()
            .find(|decision| decision.xml_hash == id)
            .unwrap()
            .state
    }

    #[test]
    fn late_original_completes_a_cross_batch_retification_chain() {
        let original = event("original", "r1", None);
        let correction = event("correction", "r2", Some("r1"));
        let last = event("last", "r3", Some("r2"));
        assert!(reconcile(&[last.clone(), correction.clone()])
            .iter()
            .all(|item| item.state == "pending"));
        let actual = reconcile(&[correction.clone(), last.clone(), original.clone()]);
        assert_eq!(actual, reconcile(&[original, correction, last]));
        assert_eq!(state(&actual, "original"), "superseded");
        assert_eq!(state(&actual, "correction"), "superseded");
        assert_eq!(state(&actual, "last"), "effective");
    }

    #[test]
    fn exclusion_can_arrive_first_and_does_not_revive_predecessors() {
        let original = event("original", "r1", None);
        let correction = event("correction", "r2", Some("r1"));
        let exclusion = exclusion("r2");
        assert_eq!(
            state(&reconcile(&[exclusion.clone()]), "exclusion"),
            "pending"
        );
        let actual = reconcile(&[exclusion, correction, original]);
        assert_eq!(state(&actual, "original"), "superseded");
        assert_eq!(state(&actual, "correction"), "excluded");
        assert_eq!(state(&actual, "exclusion"), "exclusion_applied");
    }

    #[test]
    fn a_new_original_can_follow_an_excluded_declaration() {
        let actual = reconcile(&[
            event("old", "old-receipt", None),
            exclusion("old-receipt"),
            event("new", "new-receipt", None),
        ]);
        assert_eq!(state(&actual, "old"), "excluded");
        assert_eq!(state(&actual, "new"), "effective");
    }

    #[test]
    fn conflicting_receipts_reused_ids_branches_and_cycles_are_visible() {
        for records in [
            vec![
                event("a", "r1", None),
                event("b", "r1", None),
                event("c", "r2", Some("r1")),
            ],
            vec![
                event("a", "r1", None),
                event("b", "r2", Some("r1")),
                event("c", "r3", Some("r1")),
            ],
            vec![event("a", "r1", Some("r2")), event("b", "r2", Some("r1"))],
        ] {
            assert!(reconcile(&records)
                .iter()
                .all(|decision| decision.state == "conflict"));
        }
        let a = event("a", "r1", None);
        let mut b = event("b", "r2", None);
        b.event_id = a.event_id.clone();
        assert!(reconcile(&[a, b])
            .iter()
            .all(|decision| decision.state == "conflict"));
    }

    #[test]
    fn employer_environment_and_individual_payment_guides_separate_scopes() {
        let original = event("business-a", "r", None);
        let mut other = event("business-b", "r", None);
        other.authority.as_mut().unwrap().number = "00000001".into();
        let mut test_environment = event("test", "r", None);
        test_environment.authority.as_mut().unwrap().environment = "2".into();
        let mut guide_a = event("guide-a", "g1", None);
        guide_a.authority = Some(Authority {
            kind: "2".into(),
            number: "00000000000".into(),
            environment: "1".into(),
        });
        guide_a.guide = Some("1".into());
        let mut guide_b = guide_a.clone();
        guide_b.xml_hash = "guide-b".into();
        guide_b.event_id = "guide-b".into();
        guide_b.receipt = Some("g2".into());
        guide_b.guide = Some("2".into());
        let actual = reconcile(&[other, test_environment, original, guide_b, guide_a]);
        assert_eq!(
            actual
                .iter()
                .filter(|entry| entry.state == "effective")
                .count(),
            5
        );
    }

    #[test]
    fn duplicate_variants_have_a_stable_representative_and_202_is_accepted() {
        let mut later = event("z", "r1", None);
        later.response = Some("202".into());
        let mut earlier = later.clone();
        earlier.xml_hash = "a".into();
        let entries = reconcile(&[later.clone(), earlier.clone()]);
        assert_eq!(entries, reconcile(&[earlier, later]));
        assert_eq!(state(&entries, "a"), "effective");
        assert_eq!(state(&entries, "z"), "duplicate");
    }
}

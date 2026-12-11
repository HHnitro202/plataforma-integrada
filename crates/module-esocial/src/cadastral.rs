//! Allowlisted worker evidence and receipt scope for the cadastral projection.
mod absence;
pub use absence::{reconcile_periods, Absence, AbsencePeriod};

use crate::{
    business::{self, Authority, Decision, Header, Kind},
    ingestion::{child, employer_number, field, identifier_text, path, EventMetadata},
    model::Decimal,
    payroll::event::decimal,
};
use chrono::NaiveDate;
use platform_core::identifier::IdentifierKind;
use roxmltree::Node;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    Admission,
    PersonalChange,
    ContractChange,
    Termination,
    Absence,
}

impl EventType {
    pub fn code(self) -> &'static str {
        match self {
            Self::Admission => "2200",
            Self::PersonalChange => "2205",
            Self::ContractChange => "2206",
            Self::Termination => "2299",
            Self::Absence => "2230",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Contract {
    pub salary: Option<Decimal>,
    pub weekly_hours: Option<Decimal>,
    pub job_title: Option<String>,
    pub occupation: Option<String>,
    pub category: Option<String>,
    pub salary_unit: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Evidence {
    pub header: Header,
    /// S-3000 carries the kind of the event it targets.
    pub event: EventType,
    pub matricula: Option<String>,
    pub effective_on: Option<NaiveDate>,
    pub observed_on: Option<NaiveDate>,
    pub name: Option<String>,
    pub birth: Option<NaiveDate>,
    pub termination: Option<NaiveDate>,
    pub contract: Contract,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absence: Option<Absence>,
}

fn plain(node: Option<Node<'_, '_>>, label: &str, max: usize) -> Option<String> {
    let value = identifier_text(node?, label)?.trim();
    (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn date(node: Option<Node<'_, '_>>, label: &str) -> Option<NaiveDate> {
    let input = plain(node, label, 10)?;
    let parsed = NaiveDate::parse_from_str(&input, "%Y-%m-%d").ok()?;
    (parsed.format("%Y-%m-%d").to_string() == input
        && parsed >= NaiveDate::from_ymd_opt(1800, 1, 1)?)
    .then_some(parsed)
}

fn required_date(
    node: Option<Node<'_, '_>>,
    label: &str,
    issue: &mut Option<String>,
) -> Option<NaiveDate> {
    let parsed = date(node, label);
    if parsed.is_none() {
        issue.get_or_insert_with(|| "invalid_effective_date".into());
    }
    parsed
}

fn optional_date(
    node: Option<Node<'_, '_>>,
    label: &str,
    issue: &mut Option<String>,
) -> Option<NaiveDate> {
    node.and_then(|node| child(node, label))?;
    required_date(node, label, issue)
}

fn contract(node: Option<Node<'_, '_>>, issue: &mut Option<String>) -> Contract {
    let remuneration = node.and_then(|node| child(node, "remuneracao"));
    let hours = node.and_then(|node| child(node, "horContratual"));
    let mut amount = |parent: Option<Node<'_, '_>>, key: &'static str, max: Option<Decimal>| {
        child(parent?, key)?;
        let value = plain(parent, key, 32)
            .and_then(|raw| decimal(&raw, key).ok())
            .filter(|value| *value >= Decimal::ZERO && max.is_none_or(|max| *value <= max));
        if value.is_none() {
            issue.get_or_insert_with(|| "invalid_contract_amount".into());
        }
        value
    };
    Contract {
        salary: amount(remuneration, "vrSalFx", None),
        weekly_hours: amount(hours, "qtdHrsSem", Some(168.into())),
        job_title: plain(node, "nmCargo", 100),
        occupation: plain(node, "CBOCargo", 12),
        category: plain(node, "codCateg", 8),
        salary_unit: plain(remuneration, "undSalFixo", 8),
    }
}

pub(crate) fn parse(root: Node<'_, '_>, meta: &EventMetadata, hash: &str) -> Option<Evidence> {
    let wrapper = child(root, "retornoProcessamentoDownload");
    let envelope = wrapper
        .and_then(|node| path(node, &["evento", "eSocial"]))
        .unwrap_or(root);
    let node = child(envelope, &meta.event_type)?;
    let excluded = child(node, "infoExclusao");
    let is_exclusion = meta.event_type == "evtExclusao";
    let event = match meta.event_type.as_str() {
        "evtAdmissao" => EventType::Admission,
        "evtAltCadastral" => EventType::PersonalChange,
        "evtAltContratual" => EventType::ContractChange,
        "evtDeslig" => EventType::Termination,
        "evtAfastTemp" => EventType::Absence,
        "evtExclusao" => match field(excluded, "tpEvento")?.trim_start_matches("S-") {
            "2200" => EventType::Admission,
            "2205" => EventType::PersonalChange,
            "2206" => EventType::ContractChange,
            "2299" => EventType::Termination,
            "2230" => EventType::Absence,
            _ => return None,
        },
        _ => return None,
    };
    let mut issue = None;
    let authority = match (
        &meta.employer_type,
        &meta.employer_number,
        &meta.environment,
    ) {
        (Some(kind), Some(number), Some(environment))
            if matches!(environment.as_str(), "1" | "2")
                || (event == EventType::Absence
                    && matches!(environment.as_str(), "7" | "8" | "9")) =>
        {
            Some(Authority {
                kind: kind.clone(),
                number: number.clone(),
                environment: environment.clone(),
            })
        }
        _ => {
            issue = Some("invalid_employer_or_environment".into());
            None
        }
    };
    let receipt = wrapper.and_then(|node| path(node, &["recibo", "eSocial", "retornoEvento"]));
    if let Some(receipt_id) = receipt.and_then(|node| node.attribute("Id")) {
        if receipt_id != meta.event_id {
            issue.get_or_insert_with(|| "receipt_event_mismatch".into());
        }
    }
    if let Some(owner) = receipt.and_then(|node| child(node, "ideEmpregador")) {
        if authority.as_ref().is_none_or(|id| {
            field(Some(owner), "tpInsc").as_ref() != Some(&id.kind)
                || employer_number(owner).as_ref() != Some(&id.number)
        }) {
            issue.get_or_insert_with(|| "receipt_employer_mismatch".into());
        }
    }
    if let Some(environment) = receipt
        .and_then(|node| child(node, "ideEvento"))
        .and_then(|node| field(Some(node), "tpAmb"))
    {
        if meta.environment.as_ref() != Some(&environment) {
            issue.get_or_insert_with(|| "receipt_environment_mismatch".into());
        }
    }
    let id = if is_exclusion {
        excluded.and_then(|node| child(node, "ideTrabalhador"))
    } else {
        child(
            node,
            match event {
                EventType::Admission => "trabalhador",
                EventType::PersonalChange => "ideTrabalhador",
                _ => "ideVinculo",
            },
        )
    };
    let cpf = plain(id, "cpfTrab", 18).and_then(|value| IdentifierKind::Cpf.normalize(&value));
    if (!is_exclusion || id.and_then(|node| child(node, "cpfTrab")).is_some()) && cpf.is_none() {
        issue.get_or_insert_with(|| "invalid_worker_cpf".into());
    }
    let link = child(node, "vinculo");
    let matricula = if is_exclusion {
        None
    } else {
        let value = plain(
            if event == EventType::Admission {
                link
            } else {
                id
            },
            "matricula",
            30,
        );
        if !matches!(event, EventType::PersonalChange | EventType::Absence) && value.is_none() {
            issue.get_or_insert_with(|| "invalid_matricula".into());
        }
        value
    };
    let kind = if is_exclusion {
        Kind::Exclusion
    } else {
        Kind::Remuneration
    };
    let reference = if is_exclusion {
        plain(excluded, "nrRecEvt", 128)
    } else {
        plain(child(node, "ideEvento"), "nrRecibo", 128)
    };
    let retification = plain(child(node, "ideEvento"), "indRetif", 1);
    if (!is_exclusion && !matches!(retification.as_deref(), Some("1" | "2")))
        || ((is_exclusion || retification.as_deref() == Some("2")) && reference.is_none())
        || (!is_exclusion && retification.as_deref() == Some("1") && reference.is_some())
    {
        issue.get_or_insert_with(|| "invalid_receipt_reference".into());
    }
    let mut evidence = Evidence {
        header: Header {
            xml_hash: hash.into(),
            semantic_hash: business::digest(node),
            kind,
            authority,
            event_id: meta.event_id.clone(),
            receipt: receipt.and_then(|node| plain(child(node, "recibo"), "nrRecibo", 128)),
            reference,
            response: meta.response.clone(),
            retification,
            cpf,
            competence: None,
            assessment: Some(event.code().into()),
            guide: matricula.clone(),
            issue,
        },
        event,
        matricula,
        effective_on: None,
        observed_on: None,
        name: None,
        birth: None,
        termination: None,
        contract: Contract::default(),
        absence: None,
    };
    if event == EventType::Absence {
        absence::parse(node, id, is_exclusion, &mut evidence);
        return Some(evidence);
    }
    if is_exclusion {
        return Some(evidence);
    }
    let issue = &mut evidence.header.issue;
    match event {
        EventType::Absence => unreachable!("absence parsed separately"),
        EventType::Admission => {
            let regime = link.and_then(|node| child(node, "infoRegimeTrab"));
            let employment = regime.and_then(|node| child(node, "infoCeletista"));
            // For an estatutário, the layout records its actual start as exercício.
            let start = if employment.is_some() {
                required_date(employment, "dtAdm", issue)
            } else {
                required_date(
                    regime.and_then(|node| child(node, "infoEstatutario")),
                    "dtExercicio",
                    issue,
                )
            };
            evidence.effective_on = start;
            evidence.observed_on = start;
            evidence.termination = optional_date(
                link.and_then(|node| child(node, "desligamento")),
                "dtDeslig",
                issue,
            );
            evidence.contract = contract(link.and_then(|node| child(node, "infoContrato")), issue);
            evidence.name = plain(id, "nmTrab", 150);
            evidence.birth = optional_date(
                id.and_then(|node| child(node, "nascimento")),
                "dtNascto",
                issue,
            );
        }
        EventType::PersonalChange => {
            let change = child(node, "alteracao");
            let person = change.and_then(|node| child(node, "dadosTrabalhador"));
            evidence.effective_on = required_date(change, "dtAlteracao", issue);
            evidence.observed_on = evidence.effective_on;
            evidence.name = plain(person, "nmTrab", 150);
            evidence.birth = optional_date(
                person.and_then(|node| child(node, "nascimento")),
                "dtNascto",
                issue,
            );
        }
        EventType::ContractChange => {
            let change = child(node, "altContratual");
            evidence.observed_on = required_date(change, "dtAlteracao", issue);
            evidence.effective_on = optional_date(change, "dtEf", issue).or(evidence.observed_on);
            evidence.contract = contract(
                change.and_then(|node| path(node, &["vinculo", "infoContrato"])),
                issue,
            );
        }
        EventType::Termination => {
            evidence.termination = required_date(child(node, "infoDeslig"), "dtDeslig", issue);
            evidence.effective_on = evidence.termination;
            evidence.observed_on = evidence.termination;
        }
    }
    if evidence
        .birth
        .zip(evidence.effective_on)
        .is_some_and(|(birth, start)| birth > start)
        || evidence
            .termination
            .zip(evidence.effective_on)
            .is_some_and(|(end, start)| end < start)
    {
        issue.get_or_insert_with(|| "invalid_effective_date".into());
    }
    // Same employer/CPF/matrícula can have multiple dated changes. Admission
    // and termination each declare one outcome for the employment.
    evidence.header.competence = Some(match event {
        EventType::Admission | EventType::Termination => String::new(),
        _ => evidence
            .observed_on
            .map(|date| date.to_string())
            .unwrap_or_default(),
    });
    Some(evidence)
}

pub fn reconcile(events: &[Evidence]) -> Vec<Decision> {
    let headers: Vec<_> = events
        .iter()
        .map(|event| {
            let mut header = event.header.clone();
            // A receipt for another event, employer or environment cannot
            // authenticate this declaration or contest an accepted receipt.
            if matches!(
                header.issue.as_deref(),
                Some(
                    "receipt_event_mismatch"
                        | "receipt_employer_mismatch"
                        | "receipt_environment_mismatch"
                )
            ) {
                header.receipt = None;
            }
            header
        })
        .collect();
    business::reconcile_with(&headers, |event, predecessor| {
        event.assessment == predecessor.assessment
            && if event.kind == Kind::Exclusion {
                event
                    .cpf
                    .as_ref()
                    .is_none_or(|cpf| predecessor.cpf.as_ref() == Some(cpf))
            } else {
                event.cpf == predecessor.cpf
                    && event.guide == predecessor.guide
                    && (event.assessment.as_deref() != Some("2230")
                        || event
                            .competence
                            .as_deref()
                            .and_then(|date| date.split_once(':'))
                            .map(|(shape, _)| shape)
                            == predecessor
                                .competence
                                .as_deref()
                                .and_then(|date| date.split_once(':'))
                                .map(|(shape, _)| shape))
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn personal_change(id: &str, receipt: &str, reference: Option<&str>, period: &str) -> Evidence {
        Evidence {
            header: Header {
                xml_hash: id.into(),
                semantic_hash: id.into(),
                kind: Kind::Remuneration,
                authority: Some(Authority {
                    kind: "1".into(),
                    number: "12340000".into(),
                    environment: "1".into(),
                }),
                event_id: id.into(),
                receipt: Some(receipt.into()),
                reference: reference.map(str::to_owned),
                response: Some("201".into()),
                retification: Some(if reference.is_some() { "2" } else { "1" }.into()),
                cpf: Some("00000000000".into()),
                competence: Some(period.into()),
                assessment: Some("2205".into()),
                guide: None,
                issue: None,
            },
            event: EventType::PersonalChange,
            matricula: None,
            effective_on: NaiveDate::parse_from_str(period, "%Y-%m-%d").ok(),
            observed_on: NaiveDate::parse_from_str(period, "%Y-%m-%d").ok(),
            name: Some("Nome fictício".into()),
            birth: None,
            termination: None,
            contract: Contract::default(),
            absence: None,
        }
    }

    #[test]
    fn a_rectification_can_correct_a_date_but_never_crosses_environment_or_event_type() {
        let root = personal_change("first", "first-receipt", None, "2025-12-02");
        let correction = personal_change(
            "second",
            "second-receipt",
            Some("first-receipt"),
            "2025-12-04",
        );
        assert_eq!(
            reconcile(std::slice::from_ref(&correction))[0].state,
            "pending"
        );
        let decisions = |events: &[Evidence]| {
            reconcile(events)
                .into_iter()
                .map(|decision| (decision.xml_hash, decision.state))
                .collect::<Vec<_>>()
        };
        let normal = decisions(&[root.clone(), correction.clone()]);
        assert_eq!(normal[0].1, "superseded");
        assert_eq!(normal[1].1, "effective");
        assert_eq!(normal, decisions(&[correction.clone(), root.clone()]));

        let mut non_production = correction.clone();
        non_production
            .header
            .authority
            .as_mut()
            .unwrap()
            .environment = "2".into();
        assert_eq!(decisions(&[root.clone(), non_production])[1].1, "pending");

        let mut wrong_type = correction;
        wrong_type.header.assessment = Some("2200".into());
        wrong_type.event = EventType::Admission;
        assert_eq!(decisions(&[root, wrong_type])[1].1, "conflict");
    }
}

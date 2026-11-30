//! Explicit reporting-period choices shared by the browser and the server.

/// Longest inclusive interval accepted by a consultation.
pub(crate) const MAX_MONTHS: usize = 60;

#[derive(Clone, Debug, Default)]
pub(crate) struct PeriodOptions {
    pub competence_count: usize,
    pub presets: Vec<PeriodPreset>,
}

#[derive(Clone, Debug)]
pub(crate) struct PeriodPreset {
    pub label: String,
    pub first: String,
    pub last: String,
}

/// Offer choices for the available competences. Nothing is selected on the user's behalf.
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(dead_code)
)]
pub(crate) fn period_options(months: &[String]) -> PeriodOptions {
    // The repository returns unique effective competences in chronological order.
    let mut presets = months
        .chunk_by(|left, right| left.get(..4) == right.get(..4))
        .rev()
        .map(|year| PeriodPreset {
            label: year[0].get(..4).unwrap_or_default().to_owned(),
            first: year[0].clone(),
            last: year[year.len() - 1].clone(),
        })
        .collect::<Vec<_>>();
    if presets.len() > 1 {
        presets.push(PeriodPreset {
            label: "Todo o histórico".into(),
            first: months[0].clone(),
            last: months[months.len() - 1].clone(),
        });
    }
    PeriodOptions {
        competence_count: months.len(),
        presets,
    }
}

fn month_index(period: &str) -> Option<usize> {
    let (year, month) = period.split_once('-')?;
    if year.len() != 4
        || month.len() != 2
        || !period.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    let (year, month) = (year.parse::<usize>().ok()?, month.parse::<usize>().ok()?);
    (year > 0 && (1..=12).contains(&month)).then_some(year * 12 + month)
}

/// Explain why an interval cannot be consulted. Both endpoints are included.
pub(crate) fn period_problem(first: &str, last: &str) -> Option<&'static str> {
    let (Some(start), Some(end)) = (month_index(first), month_index(last)) else {
        return Some("Escolha a competência inicial e a final.");
    };
    if start > end {
        Some("A competência inicial deve ser anterior ou igual à final.")
    } else if end - start >= MAX_MONTHS {
        Some("Selecione um intervalo de até 60 competências.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_years_and_full_history_as_separate_choices() {
        let months = ["2025-12", "2026-01", "2026-02", "2026-09"].map(str::to_owned);
        let options = period_options(&months);
        let choices: Vec<_> = options
            .presets
            .iter()
            .map(|preset| {
                (
                    preset.label.as_str(),
                    preset.first.as_str(),
                    preset.last.as_str(),
                )
            })
            .collect();
        assert_eq!(options.competence_count, 4);
        assert_eq!(
            choices,
            [
                ("2026", "2026-01", "2026-09"),
                ("2025", "2025-12", "2025-12"),
                ("Todo o histórico", "2025-12", "2026-09"),
            ]
        );
    }

    #[test]
    fn keeps_single_year_choices_unique_and_does_not_offer_empty_ranges() {
        let months = ["2028-04", "2028-07"].map(str::to_owned);
        let options = period_options(&months);
        assert_eq!(options.presets.len(), 1);
        assert_eq!(options.presets[0].first, "2028-04");
        assert_eq!(options.presets[0].last, "2028-07");
        assert!(period_options(&[]).presets.is_empty());
    }

    #[test]
    fn requires_a_complete_ordered_interval_and_allows_several_years() {
        assert!(period_problem("2026-01", "2026-09").is_none());
        assert!(period_problem("2026-01", "2026-01").is_none());
        assert!(period_problem("2024-11", "2026-02").is_none());
        // Inclusive endpoints: January 2022 through December 2026 is sixty competences.
        assert!(period_problem("2022-01", "2026-12").is_none());
        for (first, last) in [
            ("", ""),
            ("2026-01", ""),
            ("", "2026-09"),
            ("2026-09", "2026-01"),
            ("2026-13", "2026-13"),
            ("0000-01", "0000-02"),
            ("2026-1", "2026-9"),
            ("2021-12", "2026-12"),
        ] {
            assert!(period_problem(first, last).is_some(), "{first}..{last}");
        }
    }
}

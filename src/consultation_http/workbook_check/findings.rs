//! Accumulated outcome of one validation run.
use module_esocial::model::Decimal;

/// Absolute tolerance at the spreadsheet boundary. Workbook cells are IEEE 754
/// doubles, so a sum of decimals can be stored as 8.360000000000001. Residues are
/// counted on the double itself: file text such as 8.359999999999999 denotes the
/// same double as 8.36 and is not a difference. The
/// tolerance is seven orders of magnitude below R$ 0.01 and 0.01 hours. Every
/// cell and every total is compared separately against an exact decimal, so
/// tolerated residues cannot add up unnoticed. Source and application figures
/// never use it.
const TOLERANCE_SCALE: u32 = 9;

pub(super) fn tolerance() -> Decimal {
    Decimal::new(1, TOLERANCE_SCALE)
}

#[derive(Debug, Default)]
pub(super) struct Findings {
    pub differences: Vec<String>,
    /// Binary residues in typed cells, which a reviewed exception must declare.
    pub input_noise: usize,
    /// Binary residues in calculated cells, such as repeating averages.
    pub formula_noise: usize,
}

impl Findings {
    pub fn fail(&mut self, message: impl Into<String>) {
        self.differences.push(message.into());
    }

    pub fn equal<T: PartialEq + std::fmt::Debug>(&mut self, place: &str, expected: &T, actual: &T) {
        if expected != actual {
            self.fail(format!(
                "{place} · expected {expected:?}, actual {actual:?}"
            ));
        }
    }

    /// Exact comparison for normalized source and application figures.
    pub fn exact(&mut self, place: &str, expected: Option<Decimal>, actual: Option<Decimal>) {
        if expected != actual {
            let show = |value: Option<Decimal>| {
                value.map_or_else(|| "absent".to_owned(), |value| value.to_string())
            };
            let delta = expected
                .zip(actual)
                .and_then(|(expected, actual)| actual.checked_sub(expected))
                .map(|delta| format!(", difference {delta}"))
                .unwrap_or_default();
            self.fail(format!(
                "{place} · expected {}, actual {}{delta}",
                show(expected),
                show(actual)
            ));
        }
    }

    /// Comparison across the spreadsheet boundary. Returns whether a tolerated residue was seen.
    pub fn excel(&mut self, place: &str, expected: Decimal, actual: Decimal) -> bool {
        if expected == actual {
            return false;
        }
        let close = actual
            .checked_sub(expected)
            .is_some_and(|delta| delta.abs() <= tolerance());
        if !close {
            self.exact(place, Some(expected), Some(actual));
        }
        close
    }

    pub fn absorb(&mut self, stage: &str, other: Findings) {
        self.differences.extend(
            other
                .differences
                .into_iter()
                .map(|message| format!("{stage} · {message}")),
        );
        self.input_noise += other.input_noise;
        self.formula_noise += other.formula_noise;
    }
}

#[test]
fn spreadsheet_tolerance_cannot_hide_a_cent_or_a_hundredth_of_an_hour() {
    let value = |text: &str| Decimal::from_str_exact(text).unwrap();
    let mut findings = Findings::default();
    assert!(findings.excel("residue", value("8.36"), value("8.360000000000001")));
    assert!(findings.differences.is_empty());
    for (expected, actual) in [
        ("8.36", "8.35"),
        ("8.36", "8.37"),
        ("131072.28", "131072.29"),
        ("999999999999.00", "999999999999.01"),
        ("8.36", "8.36000001"),
    ] {
        let before = findings.differences.len();
        assert!(!findings.excel("delta", value(expected), value(actual)));
        assert_eq!(
            findings.differences.len(),
            before + 1,
            "{expected} {actual}"
        );
    }
    let before = findings.differences.len();
    findings.exact(
        "source",
        Some(value("8.36")),
        Some(value("8.360000000000001")),
    );
    findings.exact("zero is not absent", Some(Decimal::ZERO), None);
    assert_eq!(findings.differences.len(), before + 2);
}

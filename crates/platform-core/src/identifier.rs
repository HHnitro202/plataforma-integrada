//! Canonical registration numbers shared by the registry and importers.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentifierKind {
    Cpf,
    Cnpj,
    CnpjRoot,
    Caepf,
    Cno,
}

impl IdentifierKind {
    pub fn employer(kind: &str) -> Option<Self> {
        match kind {
            "1" => Some(Self::CnpjRoot),
            "2" => Some(Self::Cpf),
            _ => None,
        }
    }

    pub fn establishment(kind: &str) -> Option<Self> {
        match kind {
            "1" => Some(Self::Cnpj),
            "3" => Some(Self::Caepf),
            "4" => Some(Self::Cno),
            _ => None,
        }
    }

    pub const fn width(self) -> usize {
        match self {
            Self::Cpf => 11,
            Self::Cnpj | Self::Caepf => 14,
            Self::CnpjRoot => 8,
            Self::Cno => 12,
        }
    }

    pub const fn letter_positions(self) -> usize {
        match self {
            Self::CnpjRoot => 8,
            Self::Cnpj => 12,
            _ => 0,
        }
    }

    pub fn normalize(self, value: &str) -> Option<String> {
        self.normalize_partial(value)
            .filter(|value| value.len() == self.width())
    }

    /// Normalize an unfinished identifier without discarding invalid characters.
    pub fn normalize_partial(self, value: &str) -> Option<String> {
        let mut canonical = String::with_capacity(self.width());
        let mut separator_at = None;
        for ch in value.chars() {
            if is_spacing(ch) {
                continue;
            }
            let index = canonical.len();
            if ch.is_ascii_digit() || (index < self.letter_positions() && ch.is_ascii_alphabetic())
            {
                if index == self.width() {
                    return None;
                }
                canonical.push(ch.to_ascii_uppercase());
            } else if matches!(self, Self::Caepf | Self::Cno) && matches!(ch, '.' | '/' | '-') {
                continue;
            } else if self.separator_at(index) == Some(ch) && separator_at != Some(index) {
                separator_at = Some(index);
            } else {
                return None;
            }
        }
        Some(canonical)
    }

    pub const fn separator_at(self, index: usize) -> Option<char> {
        match (self, index) {
            (Self::Cpf, 3 | 6) | (Self::Cnpj | Self::CnpjRoot, 2 | 5) => Some('.'),
            (Self::Cnpj, 8) => Some('/'),
            (Self::Cpf, 9) | (Self::Cnpj, 12) => Some('-'),
            _ => None,
        }
    }
}

pub fn is_spacing(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{00a0}' | '\u{202f}')
}

/// eSocial also uses full registrations for certain employer categories.
pub fn normalize_esocial_employer(kind: &str, value: &str) -> Option<String> {
    IdentifierKind::employer(kind)?
        .normalize(value)
        .or_else(|| {
            (kind == "1")
                .then(|| IdentifierKind::Cnpj.normalize(value))
                .flatten()
        })
}

/// Retain partial queries for name and matrícula matching. This optional key
/// is used only for identifier substring searches.
pub fn identifier_search_key(value: &str) -> Option<String> {
    let mut key = String::new();
    for ch in value.chars() {
        if is_spacing(ch) || matches!(ch, '.' | '/' | '-') {
            continue;
        }
        if !ch.is_ascii_alphanumeric() || key.len() == 14 {
            return None;
        }
        key.push(ch.to_ascii_uppercase());
    }
    (!key.is_empty()).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::IdentifierKind::*;

    #[test]
    fn canonical_numbers_preserve_width_leading_zeroes_and_case() {
        for (kind, masked, canonical) in [
            (Cpf, " 012.345.678-90\t", "01234567890"),
            (Cnpj, "00.123.456/0001-99", "00123456000199"),
            (Cnpj, "00.a1b.2c3/d4e5-98", "00A1B2C3D4E598"),
            (CnpjRoot, "00.a1b.2c3", "00A1B2C3"),
        ] {
            assert_eq!(kind.normalize(masked).as_deref(), Some(canonical));
            assert_eq!(kind.normalize(canonical).as_deref(), Some(canonical));
        }
    }

    #[test]
    fn rejects_malformed_or_incomplete_identifiers() {
        for value in [
            "012.345",
            "012345678900",
            "012.345@678-90",
            "012..345.678-90",
            "01.234.567-890",
            "0123456789A",
            "０1234567890",
        ] {
            assert!(Cpf.normalize(value).is_none(), "{value}");
        }
        assert!(Cnpj.normalize("00.a1b.2c3/d4e5-9Z").is_none());
        assert!(Cnpj.normalize("00a1b2c3d4e5987").is_none());
        assert!(CnpjRoot.normalize("00a1b2c3d4e598").is_none());
        assert_eq!(Cpf.normalize_partial("012.").as_deref(), Some("012"));
    }
}

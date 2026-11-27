use leptos::prelude::*;
use platform_core::{identifier::IdentifierKind, registry::Registration};

pub(super) fn display_registration(registration: &Registration, employer: bool) -> String {
    let kind = if employer {
        IdentifierKind::employer(&registration.kind)
    } else {
        IdentifierKind::establishment(&registration.kind)
    };
    kind.and_then(|kind| {
        kind.normalize(&registration.number)
            .map(|number| format_number(kind, &number))
    })
    .unwrap_or_else(|| registration.number.clone())
}

pub(crate) fn format_number(kind: IdentifierKind, canonical: &str) -> String {
    let mut display = String::new();
    for (index, ch) in canonical.chars().enumerate() {
        if let Some(separator) = kind.separator_at(index) {
            display.push(separator);
        }
        display.push(ch);
    }
    display
}

fn allowed(kind: IdentifierKind, numeric: bool, raw: &str) -> Option<String> {
    let number = kind.normalize_partial(raw)?;
    (!numeric || number.bytes().all(|byte| byte.is_ascii_digit())).then_some(number)
}

fn identity_width(value: &str) -> usize {
    value.bytes().filter(u8::is_ascii_alphanumeric).count()
}

fn display_width(kind: IdentifierKind) -> usize {
    kind.width()
        + (0..kind.width())
            .filter(|&index| kind.separator_at(index).is_some())
            .count()
}

fn exceeds_limit(kind: IdentifierKind, value: impl Iterator<Item = u16>) -> bool {
    let max_display = display_width(kind);
    let mut significant = 0;
    let mut length = 0;
    for unit in value {
        length += 1;
        significant +=
            usize::from(u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphanumeric()));
        if length > max_display || significant > kind.width() {
            return true;
        }
    }
    false
}

pub(super) fn registration_format(employer: bool, kind: &str) -> Option<IdentifierKind> {
    match (employer, kind) {
        (true, "cnpj_root") => Some(IdentifierKind::CnpjRoot),
        (true, "1") => Some(IdentifierKind::Cnpj),
        (true, kind) => IdentifierKind::employer(kind),
        (false, kind) => IdentifierKind::establishment(kind),
    }
}

fn replacement_exceeds_limit(
    kind: IdentifierKind,
    value: &str,
    start: usize,
    end: usize,
    inserted: &str,
) -> bool {
    exceeds_limit(
        kind,
        value
            .encode_utf16()
            .take(start)
            .chain(inserted.encode_utf16())
            .chain(value.encode_utf16().skip(end)),
    )
}

fn caret_after(display: &str, position: usize) -> u32 {
    if position == 0 {
        return 0;
    }
    display
        .bytes()
        .enumerate()
        .filter(|(_, ch)| ch.is_ascii_alphanumeric())
        .nth(position - 1)
        .map_or(display.len(), |(index, _)| index + 1) as u32
}

// When an edit shifts displayed separators, keep only the unchanged digits
// from the previous display and validate the inserted characters separately.
fn edited_number(
    kind: IdentifierKind,
    numeric: bool,
    previous: Option<&str>,
    raw: &str,
    caret: usize,
) -> Option<String> {
    if let Some(number) = allowed(kind, numeric, raw) {
        return Some(number);
    }
    let previous = previous?;
    if !raw.is_ascii() || caret > raw.len() {
        return None;
    }
    let (before, suffix) = raw.split_at(caret);
    let old_prefix = previous.strip_suffix(suffix)?;
    let unchanged = before
        .bytes()
        .zip(old_prefix.bytes())
        .take_while(|(new, old)| new == old)
        .count();
    let inserted = &before[unchanged..];
    if !inserted.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let rebuilt: String = before[..unchanged]
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .chain(inserted.chars())
        .chain(suffix.chars().filter(char::is_ascii_alphanumeric))
        .collect();
    allowed(kind, numeric, &rebuilt)
}

fn input_error(kind: IdentifierKind, numeric: bool) -> &'static str {
    match kind {
        IdentifierKind::Cpf => "Informe um CPF com 11 dígitos.",
        IdentifierKind::Cnpj if numeric => "Informe um CNPJ com 14 dígitos.",
        IdentifierKind::Cnpj => "Informe 12 letras ou números e 2 dígitos finais para o CNPJ.",
        IdentifierKind::CnpjRoot if numeric => "Informe os 8 dígitos da raiz do CNPJ.",
        IdentifierKind::CnpjRoot => {
            "Informe os 8 caracteres da raiz do CNPJ, usando letras ou números."
        }
        IdentifierKind::Caepf => "Informe um CAEPF com 14 dígitos.",
        IdentifierKind::Cno => "Informe um CNO com 12 dígitos.",
    }
}

#[component]
pub(super) fn IdentifierInput(
    kind: Signal<Option<IdentifierKind>>,
    value: Signal<String>,
    on_edit: Callback<String>,
    #[prop(optional)] name: Option<&'static str>,
    #[prop(optional)] numeric: Signal<bool>,
    #[prop(optional)] required: Signal<bool>,
    #[prop(optional)] read_only: Signal<bool>,
    #[prop(optional)] revision: Signal<u64>,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let invalid = RwSignal::new(None::<(IdentifierKind, String)>);
    let limit_notice = RwSignal::new(None::<usize>);
    let input_context = Memo::new(move |_| (kind.get(), revision.get()));
    Effect::new(move |_| {
        input_context.track();
        invalid.set(None);
        limit_notice.set(None);
    });
    let canonical = Memo::new(move |_| {
        let kind = kind.get()?;
        allowed(kind, numeric.get(), &value.get())
    });
    let display = Memo::new(move |_| {
        let value = value.get();
        let Some(kind) = kind.get() else {
            return value;
        };
        if value.is_empty() {
            if let Some(raw) = invalid.with(|draft| {
                draft
                    .as_ref()
                    .filter(|(old_kind, _)| *old_kind == kind)
                    .map(|(_, raw)| raw.clone())
            }) {
                return raw;
            }
        }
        canonical.with(|number| {
            number
                .as_ref()
                .map_or(value, |number| format_number(kind, number))
        })
    });
    let error = Memo::new(move |_| {
        let kind = kind.get()?;
        let empty = display.with(String::is_empty);
        if empty && !required.get() {
            return None;
        }
        (canonical.with(|number| {
            number
                .as_ref()
                .is_none_or(|number| number.len() != kind.width())
        }))
        .then(|| input_error(kind, numeric.get()))
    });

    Effect::new(move |_| {
        if let Some(element) = input.get() {
            element.set_custom_validity(error.get().unwrap_or_default());
        }
    });

    let accept = move |kind: IdentifierKind, number: String, position: usize| {
        invalid.set(None);
        if let Some(element) = input.get_untracked() {
            let formatted = format_number(kind, &number);
            element.set_value(&formatted);
            let caret = caret_after(&formatted, position);
            let _ = element.set_selection_range(caret, caret);
        }
        on_edit.run(number);
    };

    view! {
        <input type="text" node_ref=input readonly=move || read_only.get()
            disabled=move || kind.with(Option::is_none)
            maxlength=move || kind.get().map(display_width)
            required=move || required.get() autocapitalize="characters" spellcheck="false"
            inputmode=move || if kind.get().is_some_and(|kind|kind.letter_positions() > 0) && !numeric.get() { "text" } else { "numeric" }
            prop:value=move || display.get()
            aria-invalid=move || if error.get().is_some() && !display.with(String::is_empty) { "true" } else { "false" }
            on:beforeinput=move |event| {
                if !event.cancelable() { return; }
                let Some(element) = input.get_untracked() else { return; };
                let Some(kind) = kind.get_untracked() else { return; };
                let Some(start) = element.selection_start().ok().flatten() else { return; };
                let Some(end) = element.selection_end().ok().flatten() else { return; };
                if let Some(inserted) = event.data() {
                    if replacement_exceeds_limit(kind, &element.value(), start as usize, end as usize, &inserted) {
                        event.prevent_default();
                        limit_notice.set(Some(kind.width()));
                    }
                    return;
                }
                let backwards = match event.input_type().as_str() {
                    "deleteContentBackward" => true,
                    "deleteContentForward" => false,
                    _ => return,
                };
                if end != start {
                    return;
                }
                let Some(mut number) = canonical.get_untracked() else { return; };
                let displayed = format_number(kind, &number);
                if displayed != element.value() { return; }
                let start = start as usize;
                let separator = if backwards { start.checked_sub(1) } else { Some(start) };
                let Some(separator) = separator.and_then(|index| displayed.as_bytes().get(index)) else { return; };
                if separator.is_ascii_alphanumeric() { return; }
                let digits_before = identity_width(&displayed[..start]);
                let remove = if backwards { digits_before - 1 } else { digits_before };
                if remove < number.len() {
                    event.prevent_default();
                    limit_notice.set(None);
                    number.remove(remove);
                    accept(kind, number, remove);
                }
            }
            on:paste=move |_event| {
                #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
                {
                    let Some(kind) = kind.get_untracked() else { return; };
                    let Some(element) = input.get_untracked() else { return; };
                    let Some(start) = element.selection_start().ok().flatten() else { return; };
                    let Some(end) = element.selection_end().ok().flatten() else { return; };
                    let Some(pasted) = _event.clipboard_data().and_then(|data| data.get_data("text/plain").ok()) else { return; };
                    if replacement_exceeds_limit(kind, &element.value(), start as usize, end as usize, &pasted) {
                        _event.prevent_default();
                        limit_notice.set(Some(kind.width()));
                    }
                }
            }
            on:input=move |event| {
                let Some(kind) = kind.get_untracked() else { return; };
                let raw = event_target_value(&event);
                if exceeds_limit(kind, raw.encode_utf16()) {
                    if let Some(element) = input.get_untracked() {
                        element.set_value(&display.get_untracked());
                    }
                    limit_notice.set(Some(kind.width()));
                    return;
                }
                limit_notice.set(None);
                let position = input.get_untracked()
                    .and_then(|element| element.selection_start().ok().flatten())
                    .map_or(raw.len(), |caret| caret as usize);
                let old_display = canonical.get_untracked().map(|number|format_number(kind, &number));
                if let Some(number) = edited_number(kind, numeric.get_untracked(), old_display.as_deref(), &raw, position) {
                    let digits_before = raw.encode_utf16().take(position)
                        .filter_map(|unit| u8::try_from(unit).ok())
                        .filter(u8::is_ascii_alphanumeric).count();
                    accept(kind, number, digits_before);
                } else {
                    invalid.set(Some((kind, raw)));
                    on_edit.run(String::new());
                }
            }
        />
        {name.map(|name| view! {
            <input type="hidden" name=name prop:value=move || canonical.get().unwrap_or_default()/>
        })}
        <Show when=move || error.get().is_some() && !display.with(String::is_empty)>
            <small role="status">{move || error.get()}</small>
        </Show>
        {move || limit_notice.get().map(|width| view! {
            <small role="status">{format!("Limite de {width} caracteres para esta inscrição.")}</small>
        })}
    }
}

#[component]
pub(super) fn RegistrationInput(
    employer: bool,
    existing: Signal<Option<Registration>>,
    required: Signal<bool>,
) -> impl IntoView {
    let kind = RwSignal::new("1".to_owned());
    let letters = RwSignal::new(false);
    let number = RwSignal::new(String::new());
    let locked = Signal::derive(move || existing.with(Option::is_some));
    let revision = RwSignal::new(0_u64);
    let (kind_name, number_name, mode_name, kind_label) = if employer {
        (
            "employer_kind",
            "employer_number",
            "employer_cnpj_mode",
            "Tipo de inscrição do empregador",
        )
    } else {
        (
            "establishment_kind",
            "establishment_number",
            "establishment_cnpj_mode",
            "Tipo de inscrição do estabelecimento",
        )
    };
    Effect::new(move |_| {
        let (stored_kind, initial) = existing
            .get()
            .map(|r| (r.kind, r.number))
            .unwrap_or_else(|| ("1".into(), String::new()));
        let new_kind = if employer && stored_kind == "1" && !initial.is_empty() {
            "cnpj_root".into()
        } else {
            stored_kind
        };
        letters.set(initial.bytes().any(|ch| ch.is_ascii_alphabetic()));
        kind.set(new_kind);
        number.set(initial);
        revision.update(|revision| *revision += 1);
    });
    view! {
        <div class="payroll-fields registry-fields">
            <label class="payroll-field">{kind_label}
                <select disabled=move || locked.get() prop:value=move || kind.get() on:change=move |event| {
                    kind.set(event_target_value(&event));
                    letters.set(false);
                    number.set(String::new());
                }>
                    <option value="1">"CNPJ completo"</option>
                    {if employer {
                        view! { <option value="cnpj_root">"Raiz do CNPJ (8 caracteres)"</option><option value="2">"CPF"</option> }.into_any()
                    } else {
                        view! { <option value="3">"CAEPF"</option><option value="4">"CNO"</option> }.into_any()
                    }}
                </select>
                <input type="hidden" name=kind_name prop:value=move || kind.get()/>
            </label>
            <label class="payroll-field">
                {move || match (employer, registration_format(employer, &kind.get())) {
                    (true, Some(IdentifierKind::Cnpj)) => "CNPJ completo da empresa",
                    (true, Some(IdentifierKind::CnpjRoot)) => "Raiz do CNPJ do empregador",
                    (true, _) => "CPF do empregador",
                    (false, Some(IdentifierKind::Cnpj)) => "CNPJ completo do estabelecimento",
                    (false, _) => "Número completo do estabelecimento",
                }}
                <IdentifierInput
                    kind=Signal::derive(move || kind.with(|kind| registration_format(employer, kind)))
                    value=Signal::derive(move || number.get()) on_edit=Callback::new(move |value| number.set(value))
                    name=number_name numeric=Signal::derive(move || !letters.get()) required read_only=locked revision=Signal::derive(move || revision.get())
                />
            </label>
            <Show when=move || kind.with(|kind| matches!(kind.as_str(), "1" | "cnpj_root"))>
                <fieldset class="registry-cnpj-mode" disabled=move || locked.get()>
                    <legend>"Formato do CNPJ"</legend>
                    <label>
                        <input type="radio" name=mode_name value="numeric" checked prop:checked=move || !letters.get()
                            on:change=move |_| letters.set(false)/>
                        "Numérico"
                    </label>
                    <label>
                        <input type="radio" name=mode_name value="alphanumeric" prop:checked=move || letters.get()
                            on:change=move |_| letters.set(true)/>
                        "Alfanumérico"
                    </label>
                </fieldset>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use IdentifierKind::{Cnpj, CnpjRoot, Cpf};

    #[test]
    fn limits_typing_and_paste_without_changing_the_identifier() {
        assert_eq!([Cpf, Cnpj, CnpjRoot].map(display_width), [14, 18, 10]);
        assert!(replacement_exceeds_limit(
            Cpf,
            "012.345.678-90",
            14,
            14,
            "0"
        ));
        assert!(replacement_exceeds_limit(Cpf, "", 0, 0, "012345678900"));
        assert!(replacement_exceeds_limit(Cnpj, "", 0, 0, "00A1B2C3D4E5987"));
        assert!(replacement_exceeds_limit(
            Cnpj,
            "00.A1B.2C3/D4E5-98",
            17,
            17,
            "7"
        ));
        assert!(!replacement_exceeds_limit(
            Cnpj,
            "00.A1B.2C3/D4E5-98",
            17,
            18,
            "7"
        ));
        assert!(!replacement_exceeds_limit(
            Cnpj,
            "",
            0,
            0,
            "00.A1B.2C3/D4E5-98"
        ));
        assert_eq!(registration_format(true, "1"), Some(Cnpj));
        assert_eq!(registration_format(true, "cnpj_root"), Some(CnpjRoot));
    }

    #[test]
    fn displays_identifiers_without_changing_the_canonical_value() {
        assert_eq!(format_number(Cpf, "01234567890"), "012.345.678-90");
        assert_eq!(format_number(Cnpj, "12345678000190"), "12.345.678/0001-90");
        assert_eq!(format_number(Cnpj, "00A1B2C3D4E598"), "00.A1B.2C3/D4E5-98");
        assert_eq!(format_number(CnpjRoot, "00A1B2C3"), "00.A1B.2C3");
        assert_eq!(format_number(Cpf, "0123"), "012.3");
    }

    #[test]
    fn accepts_pastes_and_middle_edits_without_truncating_invalid_input() {
        assert_eq!(
            edited_number(Cpf, true, None, "012.345.678-90", 14).as_deref(),
            Some("01234567890")
        );
        assert_eq!(
            edited_number(Cnpj, false, None, "00a1b2c3d4e598", 14).as_deref(),
            Some("00A1B2C3D4E598")
        );
        assert_eq!(
            edited_number(Cpf, true, Some("012.345.678-90"), "01.345.678-90", 2).as_deref(),
            Some("0134567890")
        );
        assert_eq!(
            edited_number(Cpf, true, Some("012.345.67"), "012.39.67", 6).as_deref(),
            Some("0123967")
        );
        assert_eq!(edited_number(Cpf, true, None, "012345678900", 12), None);
        assert_eq!(edited_number(Cpf, true, None, "012.345@678-90", 14), None);
        assert_eq!(edited_number(Cnpj, false, None, "00a1b2c3d4e59x", 14), None);
        assert_eq!(caret_after("012.345.67", 4), 5);
    }
}

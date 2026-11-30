#!/usr/bin/env bash
# Normal verification of a checkout. Uses fictional data only and needs no database.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test -p module-esocial --features registry-xlsx --locked
cargo test -p platform-web --features ssr --locked

# A filtered or removed test must not look like a pass.
listed=$(cargo test -q -p platform-web --features ssr --locked --lib workbook_check -- --list)
for name in rejects_every_export_mutation rejects_every_reference_mutation \
    rejects_correct_reports_for_other_settings rejects_a_wrong_application_report \
    accepts_mathematically_equivalent_formulas evaluates_afresh_and_ignores_stored_results \
    spreadsheet_tolerance_cannot_hide_a_cent_or_a_hundredth_of_an_hour; do
    grep -q "::$name: test" <<<"$listed" || { echo "Missing validator test: $name" >&2; exit 1; }
done

cargo check -p platform-web --lib --no-default-features --features hydrate \
    --target wasm32-unknown-unknown --locked

if command -v "${SOFFICE:-soffice}" >/dev/null; then
    cargo test -p platform-web --features ssr --locked --lib recalculates_fictional_workbooks \
        -- --ignored --nocapture
else
    echo 'SKIPPED: recalculation by a second engine. LibreOffice is not installed.'
fi

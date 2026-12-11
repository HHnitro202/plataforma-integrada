# Validating overtime workbooks

This page explains what the workbook validator accepts, why, and how to run it. All confidential inputs and outputs stay in a private directory outside Git, such as the ignored `fixtures/private/`.

## Which period the report uses

A monthly worksheet shows the S-1200 declaration competence from `ideEvento/perApur`. Raw quantity and amount come from `qtdRubr` and `vrRubr` of current-period items in reconciled, accepted declarations. Prior-period items have their own `perRef`. S-1210 payment dates have no role.

Selecting a company leaves both competences blank. Choose a year or **Todo o histórico** under **Período disponível**, or type both endpoints. Both are included. The page and the export follow the applied consultation, so editing a filter afterwards changes neither until **Consultar** is used again.

## Stored results are not calculations

An XLSX formula cell holds two independent things: the formula and the result that some program stored with it. Reading a workbook normally returns the stored result. A formula can be wrong while its stored result is right, and a comparison of results alone will pass.

Opening or converting a file does not settle this. Spreadsheet applications may keep stored results when they load a file. LibreOffice does so by default for files it did not write, so a converted copy repeats the old results. An earlier audit concluded from such a copy that the formulas had been recalculated. They had not.

The validator therefore checks each calculated cell three ways:

1. **Stored result** against the expected figure.
2. **Fresh evaluation** by an engine that never reads a stored result.
3. **Evaluation after changing the inputs**: raw values, quantities, switches, rate and divisor. A constant, a wrong reference, a truncated range or a missing dependency gives a wrong figure here even when the current data hides it.

Generated workbooks may use any equivalent formula. The reference is a frozen fixture and must keep its exact formula text.

## Acceptance criteria come from outside

The expected period and settings never come from the workbook under validation. They are written in a specification file, and every field is required, including nulls. Unknown fields are rejected. Keep the real file private.

```json
{
  "company_name": "Empresa fictícia",
  "employer": {"kind": "1", "number": "00A1B2C3"},
  "source_tables": ["A"],
  "rubrics": [
    {"code": "42", "table": "", "description": "HE 50%", "include_value": true, "count_hours": true}
  ],
  "expected": {
    "workers": 1, "workers_with_value": 1, "rows": 3,
    "value": "100.00", "hours": "4.00", "additional": "4.5000", "final_amount": "104.5000",
    "by_matricula": {"0001": {"value": "100.00", "hours": "4.00"}}
  },
  "reference": {
    "sha256": "…", "zero_filled_absent_rows": 0, "zero_filled_missing_quantities": 0,
    "zero_filled_worker_months": 0, "binary_noise_inputs": 0, "matricula_labels": []
  },
  "variants": {
    "company-inclusive": {
      "divisor": 3,
      "applied_catalogs": ["Catálogo · Fonte · Perfil · 2026-01 a 2026-03"],
      "query": {
        "company_id": 1, "first": "2026-01", "last": "2026-03", "name": "", "cpf": "",
        "matricula": "", "status": null, "group": "person", "coverage": "with_remuneration",
        "overtime": "all", "sort": "name", "reference_profile": false, "catalog_id": null,
        "profile_id": null, "average_method": "inclusive", "rate": "0.045", "overrides": []
      }
    }
  }
}
```

The complete embedded query is compared in both directions after normalization: text filters are trimmed and lowercased, rates lose trailing zeros, and an empty rate means 4.5% only under the diagnostic reference profile. `page` must be 1 and `worker` null. The divisor is stated separately from the method, so neither is derived from the other.

The independent model covers unrestricted consultations grouped by CPF. A specification with worker filters, a status filter, relationship grouping or overrides is refused rather than partly checked.

### Rubric tables

Rules are identified by code and table. A rule without a table covers exactly the listed `source_tables`. A source item of a configured code in any other table, or without one, is a difference. Generated rows keep their rule identity. The reference has one row per code, so it is compared with the sum of the reviewed tables of that code. Tables with different decisions cannot be summed that way and are refused.

## Numerical and representation differences

Source, PostgreSQL and application figures are compared as exact decimals.

Workbook cells are IEEE 754 doubles. At that boundary only, an absolute difference up to 0.000000001 is accepted and counted. That is seven orders of magnitude below R$ 0.01 and 0.01 hours. Every row and every total is compared separately with an exact decimal, so residues cannot add up unnoticed. Residues are counted on the double that a spreadsheet stores: the file text `8.359999999999999` denotes the same double as `8.36` and is not a difference.

Three states stay distinct:

| State | Generated workbook | Reference |
| --- | --- | --- |
| Rubric absent from an existing event | Zero, labeled **Rubrica ausente no evento** | Zero |
| Declared zero | Zero, labeled **Consta no evento** | Zero |
| Quantity omitted by every item | Blank, labeled **Quantidade original ausente ou parcial** | Zero |
| Competence without an event | Coverage label, blank in **Totais** | Zero |

The zeros of the reference are reviewed exceptions. So are its matrícula labels that list fewer relationships than the source. The specification binds them to the SHA-256 of one file and states their exact number. A new exception, a missing one, or a different file fails. They never apply to generated workbooks or to another reference.

In the reference, the hours total of **Totais por rubrica** covers a fixed set of rubric columns. It would ignore another rubric if its hours switch were turned on. The validator models that limitation.

## Run the synthetic tests

These use fictional data and need no database. They are part of `cargo test` and of the normal verification:

```bash
scripts/verify.sh
```

The script also fails if a required validator test disappears. With LibreOffice installed it repeats the calculations with a second engine. Otherwise it prints `SKIPPED`.

**Mutation controls.** Each test starts from a correct fictional export or reference, applies one unauthorized change, and requires a rejection. Changes include wrong formulas with unchanged results, truncated ranges, cross-worker references, switches, averages, divisors, phantom rows, every query field, rubric tables, worker identities, metadata, unreadable worksheets, totals, and missing or additional competences. A change that has no effect fails the test, so a misplaced mutation cannot count as a success. Correct controls and equivalent formulas must pass. When a check is added to the validator, add the mutation that it should reject first and see it accepted.

## Run the private regression

Output can identify workers. Redirect it to a private file. `scripts/run-one.sh` fails unless exactly one test ran, because Cargo succeeds when a name matches nothing. Use the runtime database account. Adding `options=-c%20default_transaction_read_only%3Don` to its URL makes every statement read-only.

```bash
umask 077
export ESOCIAL_EXPECTED_SPEC=./fixtures/private/expected.json
export ESOCIAL_REFERENCE_XLSX=./fixtures/private/reference.xlsx
export ESOCIAL_REFERENCE_ARCHIVE=./fixtures/private/source.zip

# Reference against the XML, for every variant. No database.
scripts/run-one.sh private_reference_matches_the_source > fixtures/private/reference.txt 2>&1
# XML, PostgreSQL, report and generated workbook, for every variant.
scripts/run-one.sh private_publication_matches_the_source > fixtures/private/publication.txt 2>&1
# A browser download against the XML. No database.
ESOCIAL_EXPECTED_VARIANT=company-inclusive \
ESOCIAL_EXPORTED_XLSX=./fixtures/private/download.xlsx \
    scripts/run-one.sh private_export_matches_the_source > fixtures/private/export.txt 2>&1
```

The archive must be the complete retained source of the company. An export or a reference for another interval must fail, and the output names the fields that differ. Keep one such file as a negative control.

## Recalculate with a second engine

```bash
ESOCIAL_RECALC_XLSX=./fixtures/private/download.xlsx \
    scripts/run-one.sh recalculates_private_workbook
```

The test works on temporary copies. It removes every stored result and confirms that none is left, calculates with LibreOffice, and compares each formula cell. It first does the same with a deliberately corrupted copy. If that copy shows no difference, nothing was recalculated and the test fails. Set `SOFFICE` to use another executable. To recalculate by hand, remove the stored results first or force a hard recalculation, and always include a corrupted control.

## What a pass does not prove

- The XML parser and receipt reconciler are shared with the application. The figures after them are derived independently.
- Amounts are accepted as declared to eSocial. The validator does not recalculate payroll.
- Rubric selection, the divisor and the rate are business decisions stated in the specification.
- Excel itself is not run.


## Consultation applied in the browser

Pick the authorized company, then choose a year under **Período disponível** or enter both competences. **Todo o histórico** remains an explicit choice. The results and XLSX follow the applied query until another calculation succeeds. Editing the visible draft does not replace that query. The browser sends the typed percentage to the server. Use `4,5` for a 4.5% addition. Existing clients can still send `rate: "0.045"` as a fraction. Sending both forms is invalid. A zero is an explicit rate. The reference profile applies its default when the request leaves the rate unspecified.

A missing rubric on a covered month can display zero, a declaration can carry an explicit zero and an absent source can leave the month without figures. Keep the coverage column when interpreting the XLSX. The diagnostic distinguishes exact XML/PostgreSQL decimals from spreadsheet representation. The modular reference validator checks the wide rubric totals against the same independent model used by the long-form export validator.

For a combined invocation use `scripts/run-one.sh compare_private_reference_workbook`. It requires the explicit specification and archive used by the modular validators, including the approved query, company mode and numeric expectations. With `ESOCIAL_EXPORTED_XLSX` and `ESOCIAL_EXPECTED_VARIANT` it verifies both workbooks without a database. Without an exported workbook it uses the published-rows comparison. Select company or reference mode through the specification, not by overriding its expected criteria. The two individual workbook commands remain available. Set `ESOCIAL_REFERENCE_VERBOSE=1` only when directing the resulting worker-specific diagnostics to a private file. Without it, the combined comparison reports counts and a pass/fail outcome.

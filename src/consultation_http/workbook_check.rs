//! Validation of overtime workbooks against independently specified criteria.
//!
//! - `spec` holds the acceptance criteria and compares the complete query.
//! - `model` derives every expected figure from source items.
//! - `package` and `formula` read and evaluate workbooks without stored results.
//! - `layout` has the checks shared by `export` and `reference`.
//! - `application` compares the report itself with exact decimals.
//! - `recalc` repeats the evaluation with a second engine.
//! - `mutations` proves that unauthorized changes fail, using fictional data.
//! - `private` runs the same checks on confidential local fixtures.
mod application;
mod edit;
mod export;
mod findings;
mod fixture;
mod formula;
mod layout;
mod model;
mod mutations;
mod package;
mod private;
mod recalc;
mod reference;
mod source_audit;
mod spec;

//! Validation of overtime workbooks against independently specified criteria.
//!
//! - `spec` holds the acceptance criteria and compares the complete query.
//! - `model` derives every expected figure from source items.
//! - `package` and `formula` read and evaluate workbooks without stored results.
//! - `layout` has the checks shared by `export` and `reference`.
//! - `application` compares the report itself with exact decimals.
#[allow(dead_code)]
mod application;
#[allow(dead_code)]
mod export;
#[allow(dead_code)]
mod findings;
#[allow(dead_code)]
mod formula;
#[allow(dead_code)]
mod layout;
#[allow(dead_code)]
mod model;
#[allow(dead_code)]
mod package;
#[allow(dead_code)]
mod reference;
#[allow(dead_code)]
mod source_audit;
#[allow(dead_code)]
mod spec;

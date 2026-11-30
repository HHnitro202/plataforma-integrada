//! Validation of overtime workbooks against independently specified criteria.
//!
//! - `spec` holds the acceptance criteria and compares the complete query.
//! - `model` derives every expected figure from source items.
//! - `package` and `formula` read and evaluate workbooks without stored results.
//! - `layout` has the checks shared by `export` and `reference`.
//! - `application` compares the report itself with exact decimals.
//! - `mutations` proves that unauthorized changes fail, using fictional data.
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
mod reference;
mod source_audit;
mod spec;

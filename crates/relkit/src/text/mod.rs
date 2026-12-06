//! Text decoding and the string semantics the rules depend on.
//!
//! The audit's findings are defined by what the Python reference computes, so each
//! function here reproduces one Python function or method and names it. The tests hold
//! them to tables Python 3.15.2 produced (the generator `tools/python_tables.py` of tag
//! `v1.0.0`).

pub mod classes;
pub mod decode;
pub mod glob;
pub mod paths;
pub mod pystr;
#[rustfmt::skip]
mod python_classes;
#[cfg(test)]
pub(crate) mod tests;
pub mod unicode;

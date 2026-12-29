//! The repository layer without UI: reads through gix, writes through the
//! git CLI, line status and the log graph.

pub mod blame;
pub mod cli;
pub(crate) mod conflict;
pub mod graph;
pub mod line_status;
pub mod model;
pub mod read;
pub mod shelf;

#[cfg(test)]
mod tests;

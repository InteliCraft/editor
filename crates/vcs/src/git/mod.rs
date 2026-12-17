//! The repository layer without UI: reads through gix, writes through the
//! git CLI, line status and the log graph.

pub mod cli;
pub mod graph;
pub mod line_status;
pub mod model;
pub mod read;

#[cfg(test)]
mod tests;

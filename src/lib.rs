//! What the window (`main.rs`) and the command line (`bin/cli.rs`) share.
pub mod breakdown;
pub mod catalog;
pub mod engine;
pub mod journal;
pub mod report;
pub mod swap;
#[cfg(windows)]
pub mod ops;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
pub mod win_memory;
#[cfg(windows)]
pub mod win_swap;

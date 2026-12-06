//! The Glyphbind command line as a library: the `glyphbind` program (src/main.rs) and the
//! desktop program's `--cli` mode both run it.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

mod cli;

pub use cli::main_from;

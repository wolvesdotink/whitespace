//! Fills a hub made for it with people and plays them, to learn what a
//! server carries and what gives way first. `docs/load-tests.md` says how to
//! run it.

#![expect(clippy::print_stdout, reason = "its tables are its output")]

mod fill;
mod hub;
mod look;
mod person;
mod run;

pub use fill::fill;
pub use hub::Hub;
pub use look::look;
pub use person::rehearse;
pub use run::run;

/// Why a step of the program failed.
pub type Fault = Box<dyn std::error::Error + Send + Sync>;

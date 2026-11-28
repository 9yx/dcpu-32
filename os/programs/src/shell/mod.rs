mod syntax;
pub use syntax::{Error, Pipeline, MAX_LINE};

#[cfg(target_arch = "dcpu32")]
mod directory;
#[cfg(target_arch = "dcpu32")]
mod run;
#[cfg(target_arch = "dcpu32")]
pub use run::run;

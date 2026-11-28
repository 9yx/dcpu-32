mod syntax;
pub use syntax::{Error, Pipeline, RedirectKind, Redirection, MAX_LINE};

#[cfg(target_arch = "dcpu32")]
mod directory;
#[cfg(target_arch = "dcpu32")]
mod foreground;
#[cfg(target_arch = "dcpu32")]
mod jobs;
#[cfg(target_arch = "dcpu32")]
mod redirection;
#[cfg(target_arch = "dcpu32")]
mod run;
#[cfg(target_arch = "dcpu32")]
pub use run::run;

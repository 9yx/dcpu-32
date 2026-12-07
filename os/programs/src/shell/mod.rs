mod arithmetic;
mod ifs;
mod parameters;
#[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
mod variables;
mod syntax;
#[cfg(any(target_arch = "dcpu32", test))]
mod vi;
pub use syntax::{Error, Pipeline, RedirectKind, Redirection, MAX_LINE};

#[cfg(target_arch = "dcpu32")]
mod directory;
#[cfg(target_arch = "dcpu32")]
mod foreground;
#[cfg(target_arch = "dcpu32")]
mod getopts;
#[cfg(any(target_arch = "dcpu32", test))]
#[cfg_attr(not(target_arch = "dcpu32"), allow(dead_code))]
mod jobs;
#[cfg(target_arch = "dcpu32")]
mod pathname;
#[cfg(target_arch = "dcpu32")]
mod read_fields;
#[cfg(target_arch = "dcpu32")]
mod redirection;
#[cfg(target_arch = "dcpu32")]
mod run;
#[cfg(target_arch = "dcpu32")]
mod ulimit;
#[cfg(any(target_arch = "dcpu32", test))]
mod umask;
#[cfg(target_arch = "dcpu32")]
mod wait;
#[cfg(target_arch = "dcpu32")]
pub use run::{run, DEFAULT_PATH};

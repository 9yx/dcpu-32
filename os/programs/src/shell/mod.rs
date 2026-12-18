mod arithmetic;

/// Evaluate integer expressions without inheriting or modifying shell variables.
#[cfg(any(test, all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn integer_expression(text: &[u8]) -> Result<i32, syntax::Error> {
    let mut empty = variables::Bindings::Read(variables::View::EMPTY);
    arithmetic::evaluate(text, &mut empty, parameters::UnsetPolicy::Wordexp, None)
}
mod ifs;
mod parameters;
#[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test)), allow(dead_code))]
mod variables;
mod syntax;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod vi;
pub use syntax::{Error, Pipeline, RedirectKind, Redirection, MAX_LINE};

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod directory;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod foreground;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod getopts;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
#[cfg_attr(not(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))), allow(dead_code))]
mod jobs;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod pathname;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod read_fields;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod redirection;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod run;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod ulimit;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
mod umask;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod wait;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use run::{run, DEFAULT_PATH};

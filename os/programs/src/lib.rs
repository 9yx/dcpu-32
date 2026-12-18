#![no_std]

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use dcpu32_user::accounts;
#[cfg(all(test, feature = "text-extras"))]
mod bc;
pub mod calendar;
pub mod calendar_format;
pub mod comm;
pub mod count;
pub mod cut;
pub mod expr;
pub mod fields;
pub mod file_mode;
pub mod fold;
#[cfg(test)]
#[path = "bin/grep/fixed.rs"]
mod grep_fixed;
pub mod join;
pub mod nl;
pub mod od;
pub mod paste;
pub mod path;
#[cfg(feature = "graphics")]
pub mod gpi_path;
pub mod printf;
#[cfg(feature = "graphics")]
pub mod hgc;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gpu;
pub mod listing;
#[cfg(any(test, all(target_arch = "aarch64", target_os = "none")))]
pub mod m4;
#[cfg(any(test, all(target_arch = "aarch64", target_os = "none")))]
pub mod awk;
#[cfg(any(test, all(target_arch = "aarch64", target_os = "none")))]
pub mod generators;
pub mod priority;
pub mod shell;
pub mod sort;
pub mod split;
pub mod tabs;
pub mod terminal_messages;
pub mod test_expression;
pub mod tr;
pub mod uniq;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod test_command;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod pwd;

#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gdi_files;
#[cfg(feature = "fontations")]
pub mod opentype;
#[cfg(feature = "vello-cpu")]
pub mod vello;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gpi_files;
#[cfg(all(feature = "printer", any(target_arch = "dcpu32", target_os = "none")))]
pub mod gpi_input;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
mod pmwin_abi;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod pm_apps;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
mod pmwin_semaphore;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub use pmwin_semaphore::FsrSemaphore;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gpi_window_dc;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gpi_printer;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod user_files;
#[cfg(all(target_arch = "dcpu32", feature = "graphics"))]
pub mod gdi_spool;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod io;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod kill_command;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod ownership;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod file_copy;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub mod file_remove;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
pub mod startup;

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
extern crate alloc;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
extern crate self as dcpu32_programs;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub mod tablet;

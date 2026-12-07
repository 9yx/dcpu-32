#![no_std]
#![no_main]

use dcpu32_programs::{pm_apps::{run, App}, startup::Startup};

dcpu32_programs::entry!(start; allocator);

fn start(startup: &Startup<'_>) -> i32 {
    run(App::PrintQueue, startup)
}

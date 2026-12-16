mod demo;
#[cfg(feature = "desktop")]
mod desktop;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "Usage: rusty-outlook [--demo | --help | --version]\n\n  --demo    Show a synthetic inbox offline.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => println!("{USAGE}"),
        [arg] if arg == "--help" || arg == "-h" => println!("{USAGE}"),
        [arg] if arg == "--version" || arg == "-V" => {
            println!("Rusty Outlook {}", env!("CARGO_PKG_VERSION"))
        }
        [arg] if arg == "--demo" => {
            let mail = demo::mailbox();
            #[cfg(feature = "desktop")]
            return desktop::run(mail);
            #[cfg(not(feature = "desktop"))]
            show_demo(&mail);
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(not(feature = "desktop"))]
fn show_demo(mail: &outlook_core::Mailbox) {
    println!("Rusty Outlook | Demo inbox");
    for row in mail.active_folder().unwrap().rows().iter().take(2) {
        let state = if row.unread.is_unread_in_folder() {
            "Unread"
        } else {
            "Read"
        };
        println!("{state:6}  {}", row.subject);
    }
}

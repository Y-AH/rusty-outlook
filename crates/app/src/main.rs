mod demo;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod live;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "Usage: rusty-outlook [--demo | --connect | --sign-out | --help | --version]\n\n  --demo    Show a synthetic inbox offline.\n  --connect  Open the read-only desktop reader with Microsoft sign-in.\n  --sign-out  Forget the local Chromium session. Both live options require --features desktop.";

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
            return desktop::run(Some(mail));
            #[cfg(not(feature = "desktop"))]
            show_demo(&mail);
        }
        #[cfg(feature = "desktop")]
        [arg] if arg == "--connect" => return desktop::run(None),
        #[cfg(feature = "desktop")]
        [arg] if arg == "--sign-out" => {
            if outlook_web::sign_out().is_err() {
                eprintln!(
                    "Could not remove the managed profile. Close Rusty Outlook and check profile ownership."
                );
                return ExitCode::FAILURE;
            }
            println!("Signed out of Rusty Outlook locally.");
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

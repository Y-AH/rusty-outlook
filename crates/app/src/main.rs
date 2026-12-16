mod demo;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod live;
mod synthetic;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "Usage: rusty-outlook [--demo | --connect | --sign-out | --help | --version]\n\n  --demo [scenario]    Show a synthetic inbox offline.
  --demo-persistent [scenario]    Use synthetic SQLite storage.
  Scenarios: offline, interrupted, switch. Desktop also supports slow, network, expired, denied, partial.
  --forget-demo [switch]   Clear the chosen synthetic account.\n  --connect  Open the read-only desktop reader with Microsoft sign-in.\n  --sign-out  Forget the local Chromium session. Both live options require --features desktop.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => println!("{USAGE}"),
        [arg] if arg == "--help" || arg == "-h" => println!("{USAGE}"),
        [arg] if arg == "--version" || arg == "-V" => {
            println!("Rusty Outlook {}", env!("CARGO_PKG_VERSION"))
        }
        [arg, rest @ ..]
            if (arg == "--demo" || arg == "--demo-persistent" || arg == "--forget-demo")
                && rest.len() <= 1 =>
        {
            let scenario = rest.first().map_or("", |s| s.to_str().unwrap_or("?"));
            let Some(config) = synthetic::Config::parse(arg != "--demo", scenario) else {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            };
            if arg == "--forget-demo" {
                if !matches!(scenario, "" | "switch")
                    || synthetic::Provider::open(config)
                        .and_then(|mut p| p.forget())
                        .is_err()
                {
                    eprintln!("Could not clear the synthetic account.");
                    return ExitCode::FAILURE;
                }
                println!("Synthetic account cleared.");
                return ExitCode::SUCCESS;
            }
            #[cfg(feature = "desktop")]
            return desktop::run(Some(config));
            #[cfg(not(feature = "desktop"))]
            match synthetic::Provider::open(config).and_then(|mut p| p.start()) {
                Ok(mut mail) => {
                    mail.select_folder(&"inbox".parse().unwrap());
                    if config.persistent {
                        println!(
                            "SQLite demo · {} · {:?}",
                            mail.account().as_str(),
                            config.scenario
                        );
                    }
                    show_demo(&mail)
                }
                Err(_) => {
                    eprintln!("No readable demo snapshot. Run --demo-persistent first.");
                    return ExitCode::FAILURE;
                }
            }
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

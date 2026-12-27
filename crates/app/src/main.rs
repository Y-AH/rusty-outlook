mod demo;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod live;
#[cfg(feature = "desktop")]
mod mcp;
mod synthetic;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "Usage: rusty-outlook [option]

  Open your mailbox in Rusty Outlook.

  --demo                   Open a synthetic inbox in memory.
  --demo showcase          Open the synthetic work-mail showcase.
  --demo mcp               Exercise Inbox events in the desktop demo.
  --demo-persistent        Use synthetic SQLite storage.
  --forget-demo [switch]   Clear one synthetic account with the reader closed.
  --sign-out               Forget the managed Chromium profile.
  --version                Show version.
  --help                   Show this message.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        #[cfg(feature = "desktop")]
        [] => return desktop::run(None),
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
                Err(error) => {
                    eprintln!(
                        "{}",
                        match error {
                            synthetic::Failure::Storage =>
                                "Demo storage unavailable. Close other persistent readers and check the state directory.",
                            synthetic::Failure::Empty =>
                                "No saved demo. Run --demo-persistent first.",
                        }
                    );
                    return ExitCode::FAILURE;
                }
            }
        }
        #[cfg(feature = "desktop")]
        [arg] if arg == "--connect" => return desktop::run(None),
        #[cfg(feature = "desktop")]
        [arg] if arg == "--sign-out" => {
            let Ok(Some(_instance)) = desktop::instance::Instance::claim(false) else {
                eprintln!(
                    "Close Rusty Outlook and use the same desktop session before signing out."
                );
                return ExitCode::FAILURE;
            };
            let cache = outlook_store::ProtectedCache::clear_system();
            let mcp = mcp::auth::forget();
            if outlook_web::sign_out().is_err() || cache.is_err() || mcp.is_err() {
                eprintln!("Could not clear all local sign-in or mailbox data.");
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

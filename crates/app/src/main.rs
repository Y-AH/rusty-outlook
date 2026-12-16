use std::env;
use std::process::ExitCode;

use outlook_core::UnreadCounts;

const USAGE: &str = "Usage: rusty-outlook [--demo | --help | --version]\n\n  --demo    Print a synthetic inbox offline.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => println!("{USAGE}"),
        [arg] if arg == "--help" || arg == "-h" => println!("{USAGE}"),
        [arg] if arg == "--version" || arg == "-V" => {
            println!("Rusty Outlook {}", env!("CARGO_PKG_VERSION"))
        }
        [arg] if arg == "--demo" => show_demo(),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn show_demo() {
    let rows = [
        (
            "Design review",
            UnreadCounts {
                in_folder: 1,
                global: 1,
            },
        ),
        (
            "Lunch plans",
            UnreadCounts {
                in_folder: 0,
                global: 2,
            },
        ),
    ];

    println!("Rusty Outlook | Demo inbox");
    for (subject, counts) in rows {
        let state = if counts.is_unread_in_folder() {
            "Unread"
        } else {
            "Read"
        };
        println!("{state:6}  {subject}");
    }
}

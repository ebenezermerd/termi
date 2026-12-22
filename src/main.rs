use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((first, rest)) if first == "run" && !rest.is_empty() => {
            match termi::run::run(rest.to_vec()) {
                Ok(code) => std::process::exit(code),
                Err(e) => {
                    eprintln!("termi: {e}");
                    ExitCode::from(127)
                }
            }
        }
        _ => {
            eprintln!("usage: termi run <command>");
            ExitCode::from(2)
        }
    }
}

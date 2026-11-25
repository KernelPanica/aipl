#![forbid(unsafe_code)]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let json = args.iter().any(|a| a == "--json");
    if let Err(e) = aiplc::cli::run(args) {
        let diag = aiplc::diag::analyze(&e);
        if json {
            eprintln!("AIPL_ERROR: {}", diag.to_json());
        } else {
            let location = diag.location.map(|l| format!(" ({l})")).unwrap_or_default();
            eprintln!("AIPL_ERROR[{}]: {}{}", diag.code, diag.message, location);
        }
        std::process::exit(1);
    }
}

#![forbid(unsafe_code)]

fn main() {
    if let Err(e) = aiplc::cli::run(std::env::args().collect()) {
        eprintln!("AIPL_ERROR: {e}");
        std::process::exit(1);
    }
}

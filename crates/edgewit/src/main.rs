//! Edgewit server binary. Bootstrap only: real server arrives through the task pipeline.

fn main() {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("edgewit {}", edgewit_core::VERSION);
        return;
    }
    eprintln!(
        "edgewit {}: server not implemented yet",
        edgewit_core::VERSION
    );
    std::process::exit(1);
}

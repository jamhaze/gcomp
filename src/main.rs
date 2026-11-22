use gcomp::Config;
use std::process;
use clap::Parser;

fn main() {
    let config: Config = Config::parse();

    if let Err(e) = gcomp::run(config) {
        eprintln!("{e}");
        process::exit(1);
    };
}

//! Runs the parser over every `.log` file in a folder and prints how many
//! events of each type it found, the same summary as the Go `cmd/logtest`,
//! so the two parsers can be compared on the same logs.
//!
//! cargo run -p gamelog --example logtest -- <log-folder>

use gamelog::Parser;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};

fn main() -> std::io::Result<()> {
    let dir = std::env::args().nth(1).expect("usage: logtest <log-folder>");
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut files = 0;

    let mut paths: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    paths.sort();

    for path in paths {
        files += 1;
        let mut parser = Parser::new();
        let reader = BufReader::new(std::fs::File::open(&path)?);
        for line in reader.split(b'\n') {
            let line = line?;
            if let Some(event) = parser.parse(&String::from_utf8_lossy(&line)) {
                *counts.entry(event.kind).or_default() += 1;
            }
        }
    }

    println!("Processed {files} log files.\n");
    println!("=== PATTERN HIT SUMMARY ===");
    for (kind, n) in &counts {
        println!("  {kind:<45} {n}");
    }
    Ok(())
}

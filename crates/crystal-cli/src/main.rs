//! Crystal command line driver.
//!
//! Subcommands:
//!   crystal --version            print the engine version (Phase 0 exit test)
//!   crystal parse <file> [opts]  parse an HTML file, print the DOM tree
//!
//! Options for `parse`:
//!   --stats              print node statistics instead of the full tree
//!   --limit N            print only the first N tree lines
//!   --show-ws-text       also print whitespace-only text nodes
//!   --full-text          do not truncate text node payloads
#![forbid(unsafe_code)]

use std::path::Path;
use std::process::exit;
use std::time::Instant;

use crystal_dom::{NodeData, PrintOptions};
use crystal_html::parse_document_with_stats;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_usage() {
    println!("crystal {} — a browser engine built from scratch in Rust", VERSION);
    println!();
    println!("USAGE:");
    println!("  crystal --version");
    println!("  crystal parse <file.html> [--stats] [--limit N] [--show-ws-text] [--full-text]");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        exit(2);
    }
    match args[0].as_str() {
        "--version" | "-V" => println!("crystal {} (phase 1: html parser)", VERSION),
        "--help" | "-h" => print_usage(),
        "parse" => cmd_parse(&args[1..]),
        other => {
            eprintln!("crystal: unknown command {:?}", other);
            print_usage();
            exit(2);
        }
    }
}

fn cmd_parse(args: &[String]) {
    let mut path: Option<&String> = None;
    let mut stats = false;
    let mut limit: Option<usize> = None;
    let mut show_ws_text = false;
    let mut full_text = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stats" => stats = true,
            "--show-ws-text" => show_ws_text = true,
            "--full-text" => full_text = true,
            "--limit" => {
                i += 1;
                limit = Some(args.get(i).and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("crystal: --limit needs a number");
                    exit(2);
                }));
            }
            other => {
                if other.starts_with('-') {
                    eprintln!("crystal: unknown flag {:?}", other);
                    exit(2);
                }
                if path.is_some() {
                    eprintln!("crystal: only one input file is supported");
                    exit(2);
                }
                path = Some(&args[i]);
            }
        }
        i += 1;
    }

    let path = path.unwrap_or_else(|| {
        eprintln!("crystal: parse needs an input file");
        exit(2);
    });

    let src = match std::fs::read_to_string(Path::new(path)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("crystal: cannot read {}: {}", path, e);
            exit(1);
        }
    };

    let t0 = Instant::now();
    let (dom, parse_stats) = parse_document_with_stats(&src);
    let elapsed = t0.elapsed();

    let elements = dom.count_elements();
    let texts = dom.count_by_type(&NodeData::Text(String::new()));
    let comments = dom.count_by_type(&NodeData::Comment(String::new()));
    let doctypes = dom.count_by_type(&NodeData::Doctype {
        name: None,
        public_id: None,
        system_id: None,
    });

    if stats {
        println!("input bytes        : {}", src.len());
        println!("elements           : {}", elements);
        println!("text nodes         : {}", texts);
        println!("comment nodes      : {}", comments);
        println!("doctype nodes      : {}", doctypes);
        println!("dom nodes total    : {}", dom.node_count());
        println!("spec parse errors  : {} (recovered)", parse_stats.parse_errors);
        println!("parse wall time    : {:?}", elapsed);
        return;
    }

    let opts = PrintOptions {
        max_text_len: if full_text { usize::MAX / 4 } else { 72 },
        skip_whitespace_only_text: !show_ws_text,
        max_depth: 64,
    };
    let rendered = dom.print_to_string(&opts);
    let lines: Vec<&str> = rendered.lines().collect();
    let shown = limit.unwrap_or(lines.len()).min(lines.len());
    for line in &lines[..shown] {
        println!("{}", line);
    }
}

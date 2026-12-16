//! Crystal HTML — the HTML5 tokenizer and tree-construction pipeline.
//!
//! Both components are original implementations of the WHATWG HTML parsing
//! spec (13.2 Parsing HTML documents). No existing engine is embedded or
//! vendored.
#![forbid(unsafe_code)]

pub mod entities;
pub mod tokenizer;
pub mod tree;

pub use tokenizer::{DoctypeToken, Tag, Token, Tokenizer};
pub use tree::{parse_document, parse_document_with_stats, ParseStats};

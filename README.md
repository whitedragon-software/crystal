# Crystal

A complete web browser engine built from scratch in Rust — not a wrapper
around Chromium, Gecko, WebKit, or Servo, and not embedding any existing
browser engine. Long-term goal: match and eventually surpass Chrome in speed
and correctness.

Current phase: **Phase 1 — HTML Parser** (complete; see ROADMAP.md).

## Workspace layout

| Crate | Purpose | Status |
| --- | --- | --- |
| `crystal-dom` | Arena-backed document tree: `Document`/`Element`/`Text`/`Comment`/`Doctype` nodes, parent/child links, traversal iterators, debug pretty-printer | Phase 1 |
| `crystal-html` | HTML5 tokenizer (full WHATWG state machine) + tree builder (insertion modes, active formatting elements, adoption agency, foster parenting) | Phase 1 |
| `crystal-cli` | `crystal` binary: `--version`, `parse <file>` tree/CLI modes | Phase 0/1 |

Upcoming crates (one per phase): `crystal-css`, `crystal-layout`,
`crystal-paint`, `crystal-net`, `crystal-js`.

## Quick start

```sh
cargo build --release
./target/release/crystal --version

# Phase 1 exit test: parse a saved real-world page and print the DOM tree
./target/release/crystal parse fixtures/wiki_rust.html --stats
./target/release/crystal parse fixtures/wiki_rust.html --limit 40

# full conformance suite (53 tests, incl. the Phase 1 exit test)
cargo test
```

## Design notes

* **Arena DOM.** Nodes live in a flat `Vec<Node>`; a `NodeId` is an index.
  No `Rc<RefCell<...>>` borrow panics, cheap traversal, cache friendly —
  the same arena will back layout boxes in Phase 3.
* **Spec-first parsing.** The tokenizer implements the WHATWG state machine
  (data / RCDATA / RAWTEXT / script data incl. double-escape states, comments,
  DOCTYPE, named + numeric character references with the windows-1252 remap).
  The tree builder implements all standard insertion modes, the stack of open
  elements with the four scope variants, active formatting elements with
  markers, reconstruction, the full adoption agency algorithm, foster
  parenting, and quirks detection.
* **Error recovery.** Spec parse errors are counted, not fatal — the parser
  produces a usable tree for malformed real-world pages.
* **Zero dependencies** for Phases 0–1 (std only). The named entity table is
  generated from the WHATWG `entities.json` by `scripts/gen_entities.py`
  (offline fallback included); regenerate with
  `python3 scripts/gen_entities.py`.

## Dependency policy

Any external dependency must measurably improve performance, correctness, or
development speed, and each use carries a comment explaining why. The one hard
rule: never embed or vendor an existing browser engine — all browser-specific
logic is original code.

## Repository hygiene

* `ROADMAP.md` — phased plan with exit tests; updated every phase.
* `CHECKLIST.md` — fine-grained per-phase checklist + deferred items.
* `CHANGELOG.md` — release notes per phase (keep-a-changelog style).
* `fixtures/` — saved real-world pages used by exit tests.
* Deliverables are shipped as a zip per phase (`crystal-phase1.zip`).

## License

MIT OR Apache-2.0.

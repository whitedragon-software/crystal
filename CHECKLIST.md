# Crystal — Build Checklist

Habit: every phase maintains its checklist here. Items are checked only when
the exit test actually demonstrates them. Deferred items stay unchecked and are
re-planned into later phases.

## Phase 0 — Project Skeleton [DONE]

- [x] Cargo workspace with decided crate split (dom / html / cli)
- [x] ROADMAP.md written with the full eight-phase plan
- [x] Exit test: `cargo build` succeeds for the whole workspace
- [x] Exit test: `crystal --version` prints the version
      (evidence: `crystal 0.2.0 (phase 1: html parser)`)

## Phase 1 — HTML Parser [DONE]

### Tokenizer (crystal-html/src/tokenizer.rs)
- [x] Input preprocessing (CRLF -> LF)
- [x] Data / RCDATA / RAWTEXT / PLAINTEXT states
- [x] Script data state incl. escape + double-escape states
      (`<script><!--<script>inner</script>-->` handled)
- [x] Tag open / end tag open / tag name, ASCII case folding
- [x] Attribute states: quoted, unquoted, duplicate-attribute recovery,
      attribute-name case folding, entity references in values with the
      legacy `=`/alnum rule
- [x] Comments: comment states incl. bogus comments, `<!-->`, `<!--->`,
      `<!--a--b-->`, `<!--a--!>`, nested-comment reconstruction
- [x] DOCTYPE states (name, PUBLIC, SYSTEM, bogus doctype, force-quirks)
- [x] `<![CDATA[` in HTML content -> bogus comment `[CDATA[...]]`
- [x] Character references: longest-prefix named (full 2231-entry WHATWG
      table, generated), legacy no-semicolon entities, numeric with
      windows-1252 remap, surrogates/out-of-range -> U+FFFD
- [x] Appropriate-end-tag tracking for raw-text elements
- [x] Text emitted as merged runs; parse errors counted

### Tree builder (crystal-html/src/tree.rs)
- [x] Insertion modes: initial, before html, before head, in head,
      in head noscript (scripting disabled), after head, in body, text,
      in table, in table text, in caption, in column group, in table body,
      in row, in cell, in select, in select in table, after body,
      in frameset, after frameset, after after body/head/frameset
- [x] Implied elements: html, head, body, tbody; implied end tags
- [x] Void elements; stray `</p>` creates an empty paragraph; `</br>` = `<br>`
- [x] Stack of open elements + default/list-item/button/table/select scopes
- [x] Active formatting elements: markers, reconstruction, full adoption
      agency algorithm (furthest block, common ancestor, 3x clone loop)
- [x] Foster parenting for text/elements/comments inside tables
      (insert before last table, or into it when parentless)
- [x] Quirks flag from DOCTYPE (reduced standards-DOCTYPE table — deferred:
      full obsolete-DOCTYPE list)
- [x] `reset the insertion mode appropriately`
- [x] Attribute merging for repeated `<html>`/`<body>` start tags
- [x] svg/math namespace recording + self-closing inside foreign subtrees
- [x] Parse error counter (recovery, never fatal)

### DOM (crystal-dom/src/lib.rs)
- [x] Document / Doctype / Element / Text / Comment node types
- [x] Arena storage, parent/child links, move semantics tree API
- [x] Traversal: descendants (pre-order), ancestors, sibling queries
- [x] Lookup helpers: by id, by tag name; counters; text_content
- [x] Debug pretty-printer with options (indentation, attribute display,
      text truncation, whitespace-only hiding)

### CLI (crystal-cli/src/main.rs)
- [x] `--version`
- [x] `parse <file>` with `--stats`, `--limit N`, `--show-ws-text`, `--full-text`

### Exit test (Phase 1 requirement)
- [x] Saved real-world page: `fixtures/wiki_rust.html`
      (https://en.wikipedia.org/wiki/Rust_(programming_language), 1,085,007
      bytes, includes Wikipedia's inline ResourceLoader scripts)
- [x] Tree structure verified: doctype + html(lang=en,dir=ltr) > head+body,
      `meta charset`, `title` text, `h1#firstHeading`, `#mw-content-text`,
      infobox table, 300+ anchors, 9,839 elements total
- [x] Debug print matches expected structure for 50+ elements
      (exit test asserts 1000+ elements and the printed h1/html lines)
- [x] Full suite green: 53 tests (20 tokenizer + 32 tree + 1 exit test)
- [x] Release CLI evidence: 1 MB parsed in ~30 ms, 5,562 spec parse errors
      recovered, tree intact

### Deferred (tracked, re-planned)
- [ ] Full foreign-content parsing (SVG/MathML tokenization + tree rules,
      case-preserving element/attribute names, integration points)
- [ ] HTML `<template>` insertion modes (template treated as a plain element
      so contents still parse)
- [ ] Full obsolete-DOCTYPE table for exact quirks-mode classification
- [ ] Encoding sniffing (BOM, `<meta charset>`); input assumed UTF-8
- [ ] Byte-level `<script>`/`<style>` streaming; `document.write` semantics
      (needs the JS event loop, Phase 6)
- [ ] Exotic nested-comment payload parity with browsers
      (`<!--<!-->`-style inputs follow the state machine's reconstruction)
- [ ] Adoption-agency micro-details beyond the spec text (bookmark edge cases)
- [ ] 512-element open-stack cap (adversarial pages)

## Phase 2 — CSS Parser & Selectors [ ]

- [ ] CSS tokenizer (CSS3 core syntax)
- [ ] Parser: rules, declarations, @media, @import
- [ ] Selector engine: tag/class/id/attribute, descendant/child/sibling
      combinators, basic pseudo-classes
- [ ] Cascade: specificity, origins, inheritance
- [ ] Initial values for ~40 core properties
- [ ] Computed-style resolution
- [ ] Exit test: CLI prints computed styles for `div.content > p` on a sample
      page

## Phase 3 — Layout Engine [ ]

- [ ] Box generation from the styled tree
- [ ] Block layout
- [ ] Inline layout with line breaking
- [ ] Width/height computation
- [ ] Margin collapsing
- [ ] Absolute positioning basics
- [ ] Exit test: box tree with correct x/y/width/height for a two-column page

## Phase 4 — Rendering & Window [ ]

- [ ] Software rasterizer: backgrounds, borders, text glyphs, images
- [ ] winit window integration, resize + repaint
- [ ] Font library integration (glyph rasterization + shaping)
- [ ] Exit test: styled real webpage visibly correct in a window

## Phase 5 — Networking [ ]

- [ ] HTTP/1.1 client over TCP (requests, chunked, redirects, gzip)
- [ ] HTTPS via rustls/native-tls with certificate validation
- [ ] Subresource loading (CSS, images)
- [ ] Exit test: fetch https://example.com; full page loads from a live URL

## Phase 6 — JavaScript Engine [ ]

- [ ] Lexer, AST parser, bytecode compiler, interpreter (ES5 first)
- [ ] DOM bindings (getElementById, querySelector, createElement,
      appendChild, innerHTML, addEventListener, setTimeout)
- [ ] Event loop integrated with rendering
- [ ] Exit test: JS builds DOM, handles a click, updates text in the window

## Phase 7 — Compositing, GPU & Performance [ ]

- [ ] wgpu tile-based compositing, dirty-rectangle repaints
- [ ] Benchmark suite (load/layout/paint/JS throughput)
- [ ] Parallel layout workers, resource caches, faster selector matching
- [ ] Exit test: Wikipedia main page at 60 FPS, 5x faster than Phase 6

## Phase 8 — Modern Web & Beyond [ ]

- [ ] CSS flexbox/grid/transitions/transforms
- [ ] JS async/await, Promises, modules, classes
- [ ] HTML forms, iframes, canvas 2D
- [ ] HTTP/2, connection pooling
- [ ] Define next roadmap (accessibility, extensions, media, WebGL...)

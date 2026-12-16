# Crystal — Roadmap

**Crystal** is a complete web browser engine built from scratch in Rust — not a
wrapper around Chromium, Gecko, WebKit, or Servo, and not embedding any
existing browser engine. Long-term goal: match and eventually surpass Chrome in
speed and correctness.

## PHASE 0 — Project Skeleton [DONE]
- Cargo workspace with separate crates (DOM, HTML, CLI; CSS/layout/paint/net/JS
  crates are added in their own phases).
- This ROADMAP.md file.
- Exit test: the full workspace builds; `crystal --version` prints the version. ✓
  (`crystal 0.1.0` at Phase 0, now `crystal 0.2.0`)

## PHASE 1 — HTML Parser [DONE]
- HTML5 tokenizer + tree builder per the WHATWG parsing spec (implicit tags,
  void elements, attributes, entities, comments, doctype, edge cases).
- Data model: Document / Element / Text / Comment nodes with parent/child
  links and a DOM tree API (arena-backed `crystal-dom` crate).
- Exit test: parse a saved real-world page (Wikipedia) into a correct tree;
  debug print matches expected structure for 50+ elements. ✓
  (see `crates/crystal-html/tests/exit_test.rs` and CHECKLIST.md)

## PHASE 2 — CSS Parser & Selectors [ ]
- CSS tokenizer + parser for CSS3 core syntax (rules, declarations, @media,
  @import), computed-style resolution.
- Selector engine: tag, class, id, attribute selectors; descendant/child/
  sibling combinators; basic pseudo-classes.
- Cascade: specificity, origins, inheritance, initial values for ~40 core
  properties (display, margin, padding, color, font-size...).
- Exit test: a CLI mode prints correct computed styles (display, color,
  font-size) for elements matching `div.content > p` on a sample page.

## PHASE 3 — Layout Engine [ ]
- Box generation from the styled tree; block layout, inline layout with line
  breaking, width/height computation, margin collapsing, absolute positioning
  basics.
- Exit test: a CLI mode outputs a box tree with correct x/y/width/height for a
  two-column page with headers, lists, and wrapped text.

## PHASE 4 — Rendering & Window [ ]
- Software rasterizer first: paint backgrounds, borders, text glyphs, images
  into a framebuffer.
- Integrate winit for a real OS window; display the rendered framebuffer.
  Handle window resize and repaint.
- Text: use a font library (e.g., rusttype/harfbuzz) for glyph rasterization
  and shaping.
- Exit test: open a window rendering a real webpage with styled text, colors,
  borders, and an image — visibly correct to the eye.

## PHASE 5 — Networking [ ]
- HTTP/1.1 client over TCP (request building, chunked transfer, redirects,
  gzip).
- HTTPS via a TLS library (rustls or native-tls) with certificate validation.
- Resource loading: fetch subresources (CSS, images) referenced by the page.
- Exit test: a CLI mode fetches and parses https://example.com; a full page
  loads into the window from a live URL.

## PHASE 6 — JavaScript Engine [ ]
- Build a JS engine: lexer, parser producing an AST, bytecode compiler,
  tree-walking or bytecode interpreter — ES5 first, then growing toward modern
  ECMAScript.
- DOM API bindings: document.getElementById, querySelector, createElement,
  appendChild, innerHTML, addEventListener, setTimeout.
- Event loop: integrate timers and events with the render loop.
- Exit test: a page with JS that builds DOM elements, handles a click, and
  updates text — all working in the window.

## PHASE 7 — Compositing, GPU & Performance [ ]
- Move painting to GPU via wgpu: tile-based compositing, dirty-rectangle
  repaints.
- Build a benchmark suite: page load time, layout time, paint time, JS
  throughput; track numbers across releases.
- Optimize: parallel layout workers, caching parsed resources, faster selector
  matching.
- Exit test: render a complex page (e.g., Wikipedia main page) at 60 FPS with
  smooth scrolling, benchmarked 5x faster than Phase 6.

## PHASE 8 — Modern Web & Beyond [ ]
- CSS: flexbox, grid, transitions, transforms.
- JS: async/await, Promises, modules, classes.
- HTML: forms, iframes, canvas 2D.
- Networking: HTTP/2, connection pooling.
- Then define the next roadmap phases (accessibility, extensions, media,
  WebGL...) toward the surpass-Chrome goal.

---

## Working rules (per phase)
- One phase (or sub-step) per response; end with a STATUS block; stop and wait.
- Print this ROADMAP.md with completed phases marked [DONE] at the start of
  each phase.
- Real, compilable code only — no stub functions pretending to work. Deferred
  work is listed explicitly under "Deferred" in STATUS and CHECKLIST.md.
- External dependencies are allowed when they measurably improve performance,
  correctness, or development speed, and each carries a comment explaining why.
  The one exception: never embed or vendor an existing browser engine — all
  browser-specific logic must be original code.

# The ParLang book

A printable (PDF) and e-reader (EPUB) reference for ParLang, generated
from the repository.

## Building

- Nix: run `git add book` first (flakes only see files tracked by git), then
  `nix build .#parlang-book`. The result contains `parlang-book.pdf`,
  `parlang-book.epub` and `glyph-test.pdf`. `nix flake check` does not
  build the book.
- Interactive: `nix develop .#book --command bash book/build-book` writes
  the same files to `book/build/`. Set `PARLANG` to choose the interpreter
  command, for example
  `PARLANG="cargo run --quiet --package parlang --bin parlang --"`.
- The build script `build-book` has no `.sh` extension. It is linted by the
  flake check `book-lint` (`nix flake check`), which runs shellcheck,
  `shfmt -i 2 -ci -sr -d` and chktex with `book/.chktexrc` on
  `preamble.tex`, `glyph-test.tex` and `parlang-book.tex`. The default dev
  shell also provides shellcheck and shfmt; plain `shfmt -d .` picks up the
  same `-i 2 -ci -sr` style from the root `.editorconfig`.

## How it works

- `chapters.txt` lists parts and chapters in order (paths are relative to
  the repository root).
- `build-book` runs the real interpreter to produce the dumps used by
  `front/reduction-walkthrough.md`, generates the example-programs appendix
  from `crates/parlang/examples/`, builds the glyph coverage test, converts
  every source with pandoc and `filters/parlang.lua`, and produces the PDF
  (`latexmk -lualatex`) and the EPUB (`pandoc --to epub3`).
- Hand-written parts are pandoc Markdown in `front/`. Listings there use
  include fences such as `{.parlang include="crates/parlang/examples/mvp.par"}`
  and must point at files the test suite or `build-book` executes.
- Do not add `.par` files under `book/`: the editor grammar tests walk the
  whole workspace for them.

## Listing highlighting

ParLang listings in the PDF are highlighted by a small lexer in
`filters/parlang.lua`. Keywords are read at build time from `KEYWORDS` in
`crates/parlang/src/parser.rs` (the editor grammars are kept in sync with
the same list by `editor_grammar_tests`). The lexer knows only comments
(`--`, nested `{- -}`, and the `#` annotations the docs use), string and
char literals, and identifiers. Every listing is checked by stripping the
markup again: the build fails if the markup would change any text (the
check proves the text is preserved, not that the colours are right).
`build-book` also fails if the example-programs appendix has no
highlighted keywords, comments or literals. A substituted font shape (for
example a missing bold mono for keywords) also fails the build. The EPUB
stays plain.

## Diagrams

Mermaid blocks are rendered from committed files in `book/diagrams/`, named
after the SHA-1 of the block text: a PDF for the print edition and a PNG for
the EPUB. `build-book` fails if a render is missing or no longer used. After
adding or changing a diagram, run the book build (it lists what is missing),
then run `bash book/tools/render-diagrams` on the host and commit
`book/diagrams/`. The script runs mermaid-cli through `nix shell`; mermaid-cli
drives Chromium, so it cannot run in the nix sandbox. It also deletes renders
that no diagram uses. If a block does not render, the script names the
document it came from and exits with an error after rendering the rest.

## Glyph coverage

`build-book` lists every non-ASCII character used by the sources, prints
them in each font in `glyph-test.pdf` and compiles that test before the
book. A character missing from every font stops the build. The table is
not part of the book; for font debugging, uncomment the `#glyphs` line in
`chapters.txt` to append it as an appendix. `glyph-test.pdf` is always
built.

## Build checks

A clean build is the test: the build fails on missing glyphs, undefined
references or citations, and rerun warnings left after latexmk. Overfull
hboxes wider than 1pt fail the build and are printed; smaller ones are
reported as a warning with their count. Fix them generically: the table
of contents widths and ragged-right headings live in `preamble.tex`, and
`filters/parlang.lua` adds break points to inline code and prose slashes
and gives tables relative column widths.

Fonts come only from the flake: `luaotfload.conf` stops luaotfload from
scanning system fonts, so a local `nix develop .#book` build uses exactly
the fonts of `nix build .#parlang-book`.

## Adding a chapter

Add a `doc|docs/NAME.md` line to `chapters.txt` in the right part. The
first level-one heading of the file becomes the chapter title.

## Writing book-safe docs

The filter adds break points to inline code, but plain prose words can
only break at a slash. Put identifiers and file names in backticks,
especially in narrow table cells, and move long numbers out of narrow
columns into prose (as the Output columns of `docs/EXAMPLES.md` do).

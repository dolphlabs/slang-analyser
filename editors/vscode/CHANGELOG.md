# Changelog

## Unreleased

- More of slang parses, formats and highlights: enum variants with a payload
  (`Circle(float)`), lifetimes (`fn f<'a>(x: &'a int)`), `*mut T`, `when` on a
  `select` arm, floats with an exponent (`1e-9`), the string escapes `\xHH`,
  `\uXXXX` and `\u{H..H}`, and a trailing comma in every list slangc takes one.
- `case Shape.Circle(r)` gives `r` its type in the arm, in hover, completion
  and goto-definition. That includes a `switch` used as a value.
- Fix: a file with a `switch` value directly inside another's arm could not be
  formatted.
- Goto-definition on `Shape.Circle` goes to the variant, not the enum, and
  works on an imported enum (`geo.Shape.Circle`).

## 0.2.3

- `else |e|` on `guard let` and `if let` parses and formats, and the name
  hovers, completes and goes to its definition with the `result`'s error type.
  Files using it showed errors and could not be formatted.

## 0.2.2

- `blocking extern fn` parses, formats and highlights. `blocking` stays free
  as a name, as in slangc.
- C interop: `extern struct`, `[T; N]`, `extern fn(..)` types, an `extern fn`
  with a body, and `include "x.h"` parse, format and highlight. The `c`
  package's functions complete and hover.
- Fix: struct tags (`` `json:"name"` ``). A file with one had no analysis at
  all, and could not be formatted.
- Fix: `pub extern fn` is offered to the packages that import it.
- Fix: formatting could change a program. It dropped the space in `&mut x`,
  turned `guard c else { .. }` into `if c { .. }`, moved top-level `let`s above
  the statements before them, split `defer f();` in two, wrote `3.0` as `3`,
  broke `case chan_send(..)`, and added `;` to a returned last expression. It
  now compares its result with the source and leaves the file alone if the
  program is not the same.
- Fix: `defer` is a keyword, a range may end in any expression (`0..n - 1`),
  and `a ?? b ?? c` groups from the right, as in slangc.

## 0.2.1

Never published: its release build did not finish. 0.2.2 is the first version
with these changes.

- Synced native package signatures with `slang v0.3.3` (503 signatures across 17
  packages, up from 160): adds `math`, `math/vec`, `unicode`, `compress`
  (`zstd`, `brotli`, `lz4`), `net` TLS hardening, QUIC (`net.quic_*`),
  low-level networking (`shutdown*`, `local_addr`, `peer_addr`, batch UDP,
  Unix `SOCK_DGRAM`, `SCM_RIGHTS` FD passing), and previously skipped
  multi-line native signatures (`net.tls_dial_until`, `net.send_to_until`,
  `net.recv_from_until`, `net.send_file_until`).

## 0.2.0

- Code completion: locals and parameters in scope (with inferred types),
  struct fields and methods after `.` (including `self.` in methods),
  enum variants after `Type.`, exported members after `pkg.` (native
  packages included), package items, builtins, and keywords. Nothing is
  offered inside strings or comments, or where a new name is declared.
- Hover and goto-definition now see `let`s in nested blocks (`if`, `for`,
  `while`, `select`, `switch` bodies) and method parameters such as
  `self`, and show doc comments on `impl` methods.
- Fix: a self-referential `let` (`let x = x.next;`) no longer crashes the
  language server with a stack overflow.
- Imports resolve like the compiler: local dirs, native packages (158
  signatures with hover + return-type inference), stdlib sources, and
  `slang.project` pins from the package cache — so `zokor.*`, `pg.*`,
  `json.*` and friends now hover, complete chains, and infer.
- `slang.project` gains `exclude` dirs and `slang.lock` hashes, mirroring
  the compiler's manifest handling.
- Parser: generic/dotted struct literals (`ScheduledJob[S] { ... }`,
  `httpc.Request { ... }`), pointer dereference (`*p`), and `peer`/`wire`/
  `until`/`fault`/`trip` lex as identifiers exactly like upstream.
- Faster rebuilds on every keystroke (docs are cached per file).

## 0.1.7

- Hover now infers call return types, struct field walks (`c.config.database`),
  `guard`/`if let` bindings with `opt`/`result` unwrapping, `err_of` bindings,
  package constants, and multi-level chains; goto-definition follows all of them.
- Parser: `pub gc struct`, `extern fn`, `map[K]V`, open slices, assigning
  `if`/`while` bodies, `link`/`wire`/`until` types (verified zero errors on
  real-world packages).
- Workspace loading is lenient: one unparsable file no longer blinds hover
  for the whole project.

## 0.1.0

- Initial release: hover with inferred types and docs, goto-definition,
  diagnostics, formatting, inlay hints, semantic tokens.
- TextMate grammar for `.sl`, language configuration, slang Dark/Light themes.
- Automatic `slanganalyser` binary download from GitHub releases with
  checksum verification and `slang.serverPath` override.

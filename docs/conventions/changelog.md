# Changelog

## Outcome

One entry per release, newest first, of what changed for an application.
This is the workspace's release record: it is the one document that tells
history, it ships into no application, and nothing in it is a form to write.

- **Breaking** lists every change that makes code written from the
  documents of the release before behave differently, or be refused. Each
  one says what the release does and names the section that teaches the form
  to write.
- **Added** and **Changed** list what a release brought that needs no edit.

The `BREAKING` table in `cargo-rahti` carries each Breaking entry in the same
words, and describes Rahti as it is: when a later change replaces an entry
there, the entry is rewritten, and the history is kept here.

`cargo rahti upgrade` prints the Breaking entries between the version a
project was last upgraded with and the tool's own, with the `file:line` of
every place the project uses the construct; see "Scaffold CLI" in
`configuration-and-tooling.md`.

## 0.3.5

### Changed

- Full page loads now apply a slotted wrapper's server-computed class before
  PulsePoint mounts, keeping flex layouts such as sidebars in place.

## 0.3.4

### Changed

- Initial documents reserve room for the route description and validate the
  description's UTF-8 once. Document assembly inserts head markup before
  the body. Whole-response Brotli uses the smallest supported window that
  covers the input, up to the encoder's maximum. Each worker reuses one
  bounded Brotli command buffer, released with its other encoder memory
  after idleness.

## 0.3.3

### Added

- Route context identifies directly awaited Rust helpers and reports
  development server timings for documents and PulsePoint navigation.
  `diagnose`, `status` and `check` flag slow routes, increases in median
  server time and large documents. See "Route performance" in `diagnostics.md`.

## 0.3.2

### Added

- `cargo rahti status --visit` now supports `--browser-session` (with `--wait`
  and `--revoke-session`) for zero-credential, in-browser approved local dev
  session handoff, and `--screenshot` (with `--full-page` and `--viewport`)
  to capture PNGs of painted pages under `.rahti/screenshots/`. See
  "Visiting Pages" and "Visual Verification (`--screenshot`)" in
  `diagnostics.md`.

## 0.3.1

### Added

- Client components can place server icons, badges and wrappers directly.
  Children keep the enclosing script and row scope. Self-closing server
  calls can read instance values when Rust places the parent.
  See "Server components inside a client template" in
  `rendering-and-components.md`.

## 0.1.0

The first beta. What an application builds on is "The Surface" in
`stability.md`, and every release after this one records here what it
changes.

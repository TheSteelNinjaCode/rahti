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

`cargo rahti upgrade` prints the Breaking entries between the version a
project was last upgraded with and the tool's own, with the `file:line` of
every place the project uses the construct; see "Scaffold CLI" in
`configuration-and-tooling.md`.

## 0.0.110

### Changed

- A handler on a component tag is a prop of that component wherever the
  component spreads `bindings`. Spread on the root of a component that has a
  `<script>`, `onclick={save()}` is the function `pp.props.onclick`, and the
  root is given a call of it that the component owns; before, only a spread
  below the root made it a prop, and the root took the caller's handler as
  its own. A click runs what the caller wrote either way.
- A component's root may write a handler beside `@{..bindings}`. The two are
  last-wins, and the component's handler calls `pp.props.onclick?.(event)`
  to run the caller's. The render refused a caller's handler there before.
- A handler prop written as a function, `onclick={save}`, is called with the
  event when the component calls the prop.

## 0.0.109

### Breaking

- `pp-style` is refused: a dynamic style is the `style` attribute, bound to
  CSS text. The runtime no longer rewrites `pp-style` to `style` or merges it
  with a static `style`, so declarations that never change are part of the
  bound string. See "Template syntax" in `pulsepoint.md`.
- `pp-spread={...object}` is refused: an object is spread as `{...object}`,
  where an attribute name goes. An element takes one, and a component tag
  takes none: the object is one named prop, spread inside the component as
  `{...pp.props.name}`. See "Template syntax" in `pulsepoint.md`.

### Added

- "The Model" in `pulsepoint.md`: the seven rules every PulsePoint
  convention applies. "Reading a Runtime Message" there: each `[PP-ERROR]`
  and `[PP-WARN]` with its cause and fix.

### Changed

- The PulsePoint bundle is rebuilt from the runtime's current source. A list
  whose rows hold components renders its unchanged rows without testing each
  one against every component that was passed children, and a component
  nested in list rows is given its identity without probing every identity
  already handed out.
- A component in a `pp-for` row may keep a string, number or boolean prop on
  the row under its inert `pp-prop-*` name.

## 0.0.108

### Breaking

- `cargo rahti status` exits 1 when a page loaded under this boot reported an
  error or the job store failed, and 0 whenever nothing failed. A script that
  branches on the exit code reads it as the report's `ok`; `status --json`
  carries `ok`, `failures` and `notes`. See "What `status` Exits With" in
  `diagnostics.md`.
- `buildOutput.large` is gone from `status --json` and MCP `server_status`.
  Read the `build-output` entry of the report's `notes`, said past
  `buildOutput.warnAtGiB` in `rahti.config.json`. See "Build output" in
  `configuration-and-tooling.md`.
- `rahti::browser::Browser::goto` is an error on a page that gets no animation
  frame. A browser test loads a page that is shown and does not replace
  `requestAnimationFrame`. See "A Hidden Page Runs No Animation Frames" in
  `testing.md`.

### Added

- Each loaded page reports whether it was visible and whether an animation
  frame has run. `cargo rahti status`, `status --json`, `cargo rahti check`
  and MCP `browser_status` carry a `hidden` or `no-frame` note for a route
  tested on a page that was not being painted.
- `rahti::browser` reads native-picker state: `is_open(selector)`,
  `show_picker(selector)`, and `expect_animation_frame()`. "Changing When a
  Picker Opens or Closes" in `pulsepoint-web-apis.md` is the supported
  pattern, with its test.
- `cargo rahti check` adds a `picker-untested` note for native-picker
  behaviour no test reads.
- The build-output sweep removes the build directories of dependency
  versions `Cargo.lock` no longer names, on the first restart after an
  upgrade. `restart` and `status` add a `build-output` note past
  `buildOutput.warnAtGiB`, 5 GiB by default.
- `cargo rahti upgrade` ends with the changes to act on and the files that
  use them.
- `stability.md` and this document.

## 0.0.107

### Breaking

- A `{…}` binding spread with `@{..bindings}` below the root of a block that
  has a `<script>` is a prop of the component. The caller's scope evaluates
  it, the element is given `pp.props.name`, and a handler arrives as a
  function. The spread is written as a plain name and the block's root is an
  element. A handler the component writes for the same event goes after the
  spread and calls the caller's as `pp.props.onchange?.(event)`. See
  "Passing everything to the input" in `rendering-and-components.md`.

### Changed

- PulsePoint renders a state change that follows an `input` or `change`
  event without waiting for an animation frame, so a page that is not being
  painted still updates its bindings.

## 0.0.106

### Breaking

- A value binding spread with `@{..bindings}` below the root of a block that
  has a `<script>` is refused at render, and the `pp-pass` relay that carried
  it is removed. 0.0.107 accepts that spread as a prop; write the form its
  entry names.

## 0.0.105

### Breaking

- A handler spread with `@{..bindings}` onto an element below a scripted
  root runs in the scope of whoever wrote the component's tag. A function
  the component declares under the same name is not the one called.

## 0.0.104

### Breaking

- A value binding spread with `@{..bindings}` below the root of a scripted
  block is carried by the runtime, and the generated `fwd-*` props that
  carried it are gone. 0.0.107 replaced this with props; write the form its
  entry names.

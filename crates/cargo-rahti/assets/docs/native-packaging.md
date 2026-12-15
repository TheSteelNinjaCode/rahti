# Native Packaging

Optional. A Rahti project is a web application, and stays one. Nothing in this
document applies until you run `cargo rahti native init`, and a project that
never does compiles, downloads and depends on none of it.

## What a native package is

The application you already have, running inside an installed program.

Your Rust backend is compiled for the target platform and runs in the packaged
process. The generated Axum router — the same one, with the same auth guard,
the same CSRF layer and the same static fallback — answers on a loopback
socket. The operating system's WebView loads it: WebView2 on Windows, Android
System WebView on Android.

So your pages, components, layouts, error boundaries, loading regions, rpcs,
streaming rpcs, uploads, sockets, sessions and PulsePoint bindings all work,
because none of them are involved. There is nothing to convert and no
compatibility subset.

The system WebView still has to implement the browser features the application
uses. Rahti UI's overlay components require the Popover API. The injected
native bridge detects that specific case: an application that renders a
`popover` on an older engine gets a visible instruction to update Android
System WebView or WebView2, while an application that uses no popover receives
no warning.

**It is not an HTML-to-native-widget compiler.** Nothing here translates
markup. What the user sees is a WebView, and the controls in it are the
browser's, not the platform's.

## Already done: what not to build

For whoever adds a feature, an agent most of all. Every row is something a
package does by default. Work on a packaged application is pages, RPCs and
rules; nothing below is rebuilt, wrapped or configured per application.

| Need | It is already | What you write |
| --- | --- | --- |
| A phone screen, a desktop screen | A route tree per package outside `src/app/`, opened through `start` | A screen under `src/native/android/` or `src/native/desktop/` |
| Room for the status bar, the cutout and the keyboard | Padded by every Android build | Nothing. No safe-area CSS for the top of the page. |
| Not behaving like a web page | The bridge turns off the WebView's right-click menu, browser keys and link dragging; each tree's stylesheet sets the platform's look | Pages to the checklists in "Make it feel native" |
| A launch screen | Installed by every Android build | Its two colours, if the defaults are wrong |
| The Back button | The WebView's history; the rahti-ui `Dialog`, `AlertDialog`, `Sheet` and `Drawer` close on it | Nothing for those. An overlay of your own owns a history entry while open. |
| Downloads | Saved to the device's Downloads | `<a download>` or an attachment response |
| Links to other sites, `target="_blank"` | Opened in the user's browser | A plain `<a>` |
| Pull to refresh | In the bridge | `data-rahti-pull-to-refresh` on the element that scrolls |
| Dialogs, notifications, vibration, toast, share | Native commands, on with no key | `window.rahtiNative.invoke(...)` behind `has(...)`, with the web fallback |
| Push on Android | Wired by the build | `native/google-services.json`, which the user supplies |
| `AUTH_SECRET` | Generated on the device | Nothing. Never set, bundle or commit one. |
| Where the database, uploads and logs go | Resolved outside the installation | Nothing. Never write beside the executable. |
| `public/` in the package | Compiled in and staged | Nothing |
| The Content-Security-Policy | The web deployment's, with Trusted Types | Nothing. Never add `'unsafe-inline'` or `'unsafe-eval'` to `script-src`. |
| Signing a test build | The machine's own key | Nothing |
| An icon at every size | `cargo rahti native icon <image>` | One square image |
| Seeing a package's screens while you build them | A browser at the package's size on `/_native/android` or `/_native/desktop` (auto-simulates the bridge; `?rahti-native=…` works on any route) | Nothing: see "Build in a browser, prove on a device" |
| Knowing a change works on a device | `build --target android --debug --device emulator`, then `native/.rahti/build.json` | Nothing |
| "Can't connect" for a hosted application | The bundled start page | Its words, if they should differ |

One thing a package changes that a page has to know: **the origin is new on
every launch**, because the embedded server's port is assigned by the operating
system. `localStorage`, `sessionStorage` and IndexedDB therefore start empty
each time. Keep what should survive a restart in a cookie, which ignores the
port, or on the server.

### Rahti UI in a package

Rahti UI components are HTML and behave in a package as they do on the web.
What is specific to one:

| Component | In a package |
| --- | --- |
| `NativeNavigation` | Built for it: a bottom bar on Android, an icon rail on Windows, absent in a browser. Put it in a tree's root layout. It reads `window.rahtiNative.platform`, so it appears on an `android.remote` hosted page too. |
| `Dialog`, `AlertDialog`, `Sheet`, `Drawer` | Close on the Back button, and stay on the page. |
| `Toast` (`window.toast`) | An HTML toast, and the fallback for `invoke("toast")`. The two are independent. |
| `Resizable` | Remembers its layout across launches, in a cookie. |
| `Popover`, `Tooltip`, `HoverCard`, `DropdownMenu`, `ContextMenu`, `Menubar` | Need the Popover API in the device's WebView; the bridge says so on screen when it is missing. |

## Prerequisites

Packaging is a separate install, which is what makes it optional:

```text
cargo install cargo-rahti-native
```

It delegates the packaging itself to Tauri's own CLI, which is another:

```text
cargo install tauri-cli --version "^2.8" --locked
```

Two tools rather than one because the Tauri CLI has to match the `tauri`
version in your `native/Cargo.toml`, which is yours to upgrade on your own
schedule.

Android additionally needs the Android SDK, the NDK, a JDK and four Rust
targets. `cargo rahti native doctor` names each missing one and the command
that supplies it. It installs nothing itself.

The JDK has to start and has to be one the generated project's Gradle can run:
Java 17 to 24 on Gradle 8.14, which is what Tauri generates today. Android
Studio's bundled `jbr` can be newer than that. A `JAVA_HOME` that fits is always
used. One that does not is passed over, for the build's process only, in favour
of a suitable JDK already on the machine, and the build prints which.

The generated `native/build.rs` links the Android library for 16 KB memory
pages, which Google Play requires of current apps.

## The commands

```text
cargo rahti native init --identifier com.example.myapp --windows --android
cargo rahti native doctor
cargo rahti native icon  public/images/logo.svg
cargo rahti native dev   --target windows
cargo rahti native dev   --target android
cargo rahti native build --target windows
cargo rahti native build --target android --format apk
cargo rahti native build --target android --format aab
cargo rahti native build --target android --debug --device emulator-5554
cargo rahti native build --target android --debug --device emulator
cargo rahti native status --wait
cargo rahti native devices
cargo rahti native emulator Medium_Phone
```

`init` takes, besides `--identifier`, `--windows` and `--android`:

| Flag | What it sets |
| --- | --- |
| `--name <name>` | `productName` and `window.title`, what the installed application is called. The first run defaults it to the cargo package name, title-cased. |
| `--app-version <v>` | `version`, `major.minor.patch`, all numeric. The first run defaults it to the cargo package version. |
| `--local <path>` | `local`: depend on a `rahti-native` checkout by path rather than by version. |
| `-f`, `--force` | Take back a generated file you have edited; what it replaces is not kept. |

A flag on a later run changes the value it names and leaves the rest of
`rahti.native.json` as it is.

`cargo rahti-native …` reaches the same tool directly, through cargo's own
subcommand dispatch. If the helper is not installed, `cargo rahti native`
prints the one line that installs it and does nothing else.

`build` copies every package this run produced into
`native/packages/<windows|android>/<release|debug>/` and prints those paths,
and nothing an earlier build left behind (see [Build outputs](#build-outputs)).

### From an agent

Every command here ends on its own, and each conclusion can be read without
scraping a terminal:

| Question | Answer |
| --- | --- |
| Can this project build? | `doctor --json`: `ready`, and each finding's `name`, `state` and `advice`. Add `--release` for what a release needs. It exits non-zero when `ready` is false. |
| Is a build running, and how far has it got? | `status --json`: `state` (`running`, `succeeded`, `failed`, `interrupted`), `pid`, `phase`, and `phases` with seconds each. The same file is `native/.rahti/build.json`, written when the build starts. |
| Wait for it, then tell me | `status --wait` (or `--timeout <seconds>`). Exits zero only for a build that succeeded. |
| What did the build produce, and what should be said about it? | `native/.rahti/build.json`: `target`, `profile`, `abi`, `device`, `installed`, `artifacts` (the files in `native/packages/`), `packages` (their directory), `warnings`, `seconds`, and `error` on failure. |
| What went wrong? | `native/.rahti/build.log` has the whole output without colour codes, and a failed build prints its last 25 lines again at the very end. |
| Which devices can I use? | `devices --json`: attached devices with `ready`, `model` and `abi`, and the AVDs this machine can start. |
| Does the change work on a device? | `build --target android --debug --device <serial\|avd\|emulator>` builds an APK for that device's ABI, installs it, starts the application and exits. An AVD that is not running is booted first. `dev --device` stays running instead, and passes the name to Tauri as it is: only `build` and `emulator` understand AVD names and `emulator`. |
| Where is the package? | `native/packages/<target>/<profile>/`, and `artifacts` in `build.json`. |

`--device` takes a serial from `adb devices`, the name of an AVD, or
`emulator` — the running emulator, or with none running the only AVD. A serial
that is not attached is refused before anything compiles. `emulator [<avd>]`
boots one on its own, detached, waits until it can take an install and prints
its serial. `--abi` builds one ABI without a device. Prefer either to a
universal package, which compiles the application four times.

A build's last line is how long it took and where: `Finished in 1m12s
(prepare 1s, rust 40s, gradle 21s, install 10s).` While one build of a project
runs, a second is refused with the first one's process and age, because it
would only wait on the first one's Cargo lock and look hung.

The build does not hold the caller's output open after it ends. Gradle starts
a daemon that lives for hours, and on Windows a daemon started under an
inherited pipe keeps that pipe open, which would leave an agent's background
task waiting for a build that had ended. The tooling's output is piped
through the build and copied to the log instead, and the build exits when
the work does.

A debug Android library is built with line tables only
(`CARGO_PROFILE_DEV_DEBUG=line-tables-only`, for the build's own process):
backtraces keep their files and lines, and the library is a fraction of the
half-gigabyte that full debug info makes it — which an emulator could not
reinstall, because a reinstall holds both copies. Set the variable yourself to
choose another level.

Everything the tool records is in `native/.rahti/`, which `native/.gitignore`
excludes:

| File | Written by | Holds |
| --- | --- | --- |
| `build.json` | `build`, from the moment it starts | The current or last build: `state`, `pid`, `command`, `started`, `phase`, `phases`, `seconds`, `artifacts`, `packages`, `warnings`, `signing`, `error`. |
| `build.log` | `build` | That build's whole output, without colour codes. Replaced by the next build. |
| `emulator.log` | `emulator`, `build --device <avd>` | The output of the last emulator this tool started. |
| `dev.log` | the application under `dev` | Development diagnostics, which carry rendered values and URLs. |

A debug package carries the values `development.env` names, and the build says
which. Keep it on your own devices.

## Build in a browser, prove on a device

A package runs the same router and the same pages as the website, so most of
the work on one is done in a browser, where a change is a restart and a
reload instead of a build and an install. The emulator and the Windows build
are for the part the operating system owns, and for the last check.

Open the package's tree in a browser at the package's size — about 400 by 850
for a phone, a desktop window for Windows:

```text
http://127.0.0.1:3000/_native/android
http://127.0.0.1:3000/_native/desktop
```

In development mode the dev client automatically publishes `window.rahtiNative`
on `/_native/android` (`platform = "android"`) and `/_native/desktop`
(`platform = "windows"`), with that platform's allowlist, so `has(...)` answers
as the package would and a component that reads `platform` (Rahti UI's
`NativeNavigation`) renders its bottom bar or icon rail. On any other route,
`?rahti-native=android` or `?rahti-native=windows` turns the simulated bridge
on for the tab across reloads and navigation; `?rahti-native=off` turns it off.

Each `invoke` is recorded in `.rahti/dev.log` as a `native` entry with the
command and its payload, listed by `cargo rahti status` and MCP
`browser_status`, and then does what the page's own web fallback does:
`alert` and `confirm` are the browser's dialogs, `notify` is a browser
`Notification`, `open_external` a new tab, `choose_file` a file input that
answers with the file's name, `toast` the application's `window.toast`, `share`
`navigator.share`. A command outside the allowlist and an `open_external` or
`share` with a link that is not `http`, `https` or `mailto` are refused as
the package refuses them. `push_token` has no stand-in and rejects.

What the simulator proves is the page's half: the screen, its layout at that
size, and that a button calls `notify` with the right payload. It does not
exist outside development mode, a release build and a static export never
contain it, and it never replaces a real bridge, so a package under `native
dev` keeps its own. `version` reads `simulated`.

### Touch is not simulated

`?rahti-native=android` simulates the bridge and nothing about input. The
desktop browser is still a mouse browser: a press produces `pointer…` and
`mouse…` events and never `touchstart`, `touchmove` or `touchend`. A swipe, a
drag or a long press written with `ontouchstart={…}` therefore does nothing
in that tab, with no error and nothing in `.rahti/dev.log`: the code is not
wrong, no touch arrives. Do not debug the handler; change how the gesture is
written or how the page is opened.

- **Write gestures with pointer events**: `onpointerdown`, `onpointermove`,
  `onpointerup`, `onpointercancel`. A finger, a pen and a mouse all produce
  them, so one handler runs in the desktop browser, the emulator and the
  device. Give the element `touch-action` for the direction the page may
  still scroll (`pan-y` for a horizontal swipe, `none` for a free drag): a
  finger that the browser takes for scrolling ends the gesture with
  `pointercancel`. `setPointerCapture` keeps the moves coming after the
  pointer leaves the element.

  ```rust
  html! {
      <div class="row-wrap">
          <div
              class="row"
              style={"touch-action: pan-y; transform: translateX(" + dx + "px)"}
              onpointerdown={press(event)}
              onpointermove={drag(event)}
              onpointerup={release()}
              onpointercancel={release()}
          >
              "Swipe to archive"
          </div>
          <script>r##"
              const [dx, setDx] = pp.state(0);
              const from = pp.ref(/** @type {number | null} */ (null));

              function press(event) {
                  from.current = event.clientX;
                  event.currentTarget.setPointerCapture(event.pointerId);
              }
              function drag(event) {
                  if (from.current !== null) setDx(event.clientX - from.current);
              }
              function release() {
                  from.current = null;
                  setDx(0);
              }
          "##</script>
      </div>
  }
  ```

- **To exercise code that needs real touch events** (a library that listens
  for them, multi-touch), turn on the browser's device emulation — the
  device toolbar of its developer tools, or the mobile viewport preset of a
  browser an agent drives — and reload the page, so that it loads as a touch
  device. A press then produces touch events as well as pointer events.
- **The emulator and a device** are where a gesture is finally proved: its
  feel under a finger, the system's own edge gestures, and scrolling against
  it.

Where each kind of change is checked:

| The change touches | Check it in | Why |
| --- | --- | --- |
| Layout, styling, components, a screen at phone or desktop size | The browser, at that size | Same HTML and CSS as the WebView |
| RPCs, validation, the database, auth, jobs | The browser and the test suite | The same router answers in a package |
| Forms, lists, state, navigation inside a tree | The browser | PulsePoint behaves the same in the WebView |
| A swipe, drag or long press written with pointer events | The browser, then the emulator | A mouse produces pointer events; see "Touch is not simulated" |
| A handler that listens for `touch…` events | The browser with device emulation on, or the emulator | A mouse produces no touch events, with or without `?rahti-native=android` |
| `NativeNavigation`, anything that reads `platform` or `has(...)` | The browser with `?rahti-native=…` | The simulated bridge answers as the package's would |
| What a native call is given | The browser with `?rahti-native=…`, then `native` entries in `cargo rahti status` | The call and its payload are recorded |
| The dialog, notification, haptic, toast or share sheet itself | A device or the emulator | Drawn by the operating system |
| The Back button, the status bar, the cutout, the keyboard, the launch screen | The emulator | Done by the Android activity, not the page |
| Pull to refresh | The emulator; a `rahti:refresh` handler can be dispatched in a browser | The gesture is the bridge's |
| Push | A device or an emulator with Google Play, and `native/google-services.json` | It travels through Firebase |
| Downloads, links to other sites | The emulator | Handed to the operating system |
| Storage that has to survive a restart | The emulator | A package's origin is new on every launch; a browser keeps its storage |
| Popover-based components on an old device | The emulator, `native doctor` | The device's WebView decides |
| A right-click, the browser keys, dragging a link | A Windows build | The bridge turns them off in a package only |
| The Windows window: size, title, icon | `native dev --target windows` | The shell owns the window |

For a coding agent, this is the order of work: build and check in the browser
first, and build a package — `cargo rahti native build --target android
--debug --device emulator` — when the change touches a row that names the
emulator or a device, or when someone asks for a package, and once before
reporting a native feature finished.

## Development reload

`dev` stays running and watches the application as well as the generated
native shell. What happens after a save depends on what changed and where the
application is running:

| Change | Windows | Android |
| --- | --- | --- |
| `src/`, `Cargo.toml`, `Cargo.lock`, `build.rs`, `rahti.config.json`, `.env` | Rebuild and restart the native application. | Rebuild, reinstall and restart it on the selected device. |
| `public/*.css` | Swap the stylesheet in the existing WebView. | Rebuild, reinstall and restart with new embedded assets. |
| Another file under `public/` | Reload the existing WebView. | Rebuild, reinstall and restart with new embedded assets. |

Rust is compiled into the application, so this is restart-based live reload,
not state-preserving hot-module replacement. Windows asset edits are the fast
case because the debug process can serve the checkout directly. Android
cannot read a directory on the development machine: its assets have to cross
the package boundary, so the automatic loop takes as long as an incremental
Android build and deployment.

The application is outside `native/`'s deliberately separate Cargo workspace.
Tauri CLI 2.8 introduced the additional watch folders needed to observe it;
`doctor` refuses an older CLI and prints the upgrade command.

## Your application has to expose its startup

The native shell starts the same application the web binary starts, by calling
one function in your library:

```rust
// src/lib.rs
pub async fn initialize_application() -> Result<ApplicationRuntime, StartupError>
```

`src/main.rs` calls it and binds the public listener. The shell calls it and
binds a loopback one. Nothing about connecting a database, applying migrations
or installing an auth policy is duplicated, and nothing about it is the
framework's — which migrations run and when is a decision your `src/lib.rs`
makes.

The split exists because Android has no `main`: the operating system loads a
library and calls into it. A project whose startup is still inside
`fn main()` cannot be packaged, and `doctor` says so with the command that
fixes it.

**Startup returns its errors rather than exiting on them.** A packaged process
that calls `std::process::exit` during startup is, from the user's side, a
program that did not open. The web binary prints and exits; the shell shows
the same sentence in a dialog.

## `rahti.native.json`

Written by `init`, beside `rahti.config.json`, with a schema file next to it.

```json
{
  "$schema": "./rahti.native.schema.json",
  "schema": 1,
  "productName": "My App",
  "identifier": "com.example.myapp",
  "version": "0.1.0",
  "targets": ["windows", "android"],
  "window": { "title": "My App", "width": 1200, "height": 800 },
  "android": { "minSdk": 24 },
  "database": { "mode": "sqlite-local" },
  "security": { "loopbackToken": true }
}
```

It holds names, sizes and identifiers. It holds **no credentials**, and there
is no field to put one in: signing is configured through the environment, and
the session key is generated on the device.

The identifier is validated to Android's rule, which is the strict one: at
least two segments, each a legal Java identifier, **no hyphens**.
`com.example.my-app` is a perfectly good Windows bundle identity and stops a
Gradle build several minutes in, so it is refused before anything is written.

`auth.cookieName` is recorded so a package keeps the same session cookie name
as your web deployment. A cookie name is not a credential — it is in every
response header the application sends. `AUTH_SECRET` is not read, not written
and not stored.

Editing this file and re-running `init` is how the shell learns a new window
size, version or target. Keys the example leaves out:

| Key | Default | What it is |
| --- | --- | --- |
| `window.resizable` | `true` | Whether the Windows window may be resized. Ignored on Android. |
| `bundle.icons` | `"native/icons"` | Where the launcher icons live, relative to the project root. The shell reads them from `native/icons/`; leave it as written. |
| `local` | absent | A `rahti-native` checkout to depend on by path, relative to the project root or absolute, written by `init --local`. For working on the framework itself, and the same checkout the project's own `cargo rahti new --local` named: two copies of one `rahti` version in a dependency graph is a collision cargo refuses. Recorded so every regeneration of `native/Cargo.toml` keeps it. |

## One application, three route trees

A phone and a desktop are different products of the same application. The
phone is the few things somebody does standing up; the desktop is the detailed
version, with room for it; the website is the website. One page tree that
reshapes itself for all three ends up serving none of them well, so each
package opens on a tree of its own:

| Tree | URL | For | Build it as |
| --- | --- | --- | --- |
| `src/app/` | `/…` | Browsers | The website, responsive if it should work in a phone's browser. `/android` and `/desktop` stay free for website pages. |
| `src/native/android/` | `/_native/android/…` | The Android package | An Android application, not a web page: one job per screen, bottom navigation, sheets rather than dialogs, large touch targets, press feedback, the system Back button, pull to refresh on lists. See "Make it feel native". |
| `src/native/desktop/` | `/_native/desktop/…` | The Windows package | A Windows application, not a web page: dense tables, several panes, a sidebar or menu bar, context menus of its own, keyboard shortcuts. See "Make it feel native". |

Because `_`-prefixed directories inside `src/app/` are private and ignored by
the router, `/_native/…` can never collide with a website route. Native trees
are also excluded from static website export (`cargo rahti build --static`),
and `src/native/<target>/layout.rs` is automatically a document root layout.

One command writes both trees, each with a first screen and a root layout that
loads the same stylesheet and runtime entry as `src/app/layout.rs`, then the
tree's own `public/css/android.css` or `public/css/desktop.css` (see "Make it
feel native"):

```text
cargo rahti generate native-routes
cargo rahti native init
```

The second line is what points each package at its tree, by recording it as
`start` in `rahti.native.json`:

```json
"start": { "windows": "/_native/desktop", "android": "/_native/android" }
```

You do not usually write it. `init` sets an entry when its tree has a page and
the entry is not there. A target with no entry opens on
`/`, and `"android": "/"` says so on purpose and is left alone. `doctor`
reports where each package opens, and warns when that page is not there: the
package would build, install and open on a 404.

Each tree has its own root layout, so the website's header is not wrapped
around a phone screen:

```rust
// src/native/android/layout.rs
pub const ROOT_LAYOUT: bool = true;

pub fn layout(children: Html) -> Html {
    html! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                // the same stylesheet and runtime entry as src/app/layout.rs
                <link href=@{rahti::asset("/css/android.css")} rel="stylesheet" />
            </head>
            <body>@{children}</body>
        </html>
    }
}
```

The rules, for whoever adds a screen:

- **A screen for one platform goes in that platform's tree and nowhere else.**
  "Add orders to the Android app" is `src/native/android/orders/page.rs`, and
  cannot break the website or the desktop package.
- **Logic is written once.** RPCs, queries and validation live in a private
  `_lib` folder or a module the trees import. A tree holds screens and layouts,
  not rules.
- **Links stay inside the tree.** A screen under `/_native/android` links to
  `/_native/android/…`.
- **A tree is not a permission.** The same router answers all three, so
  `/_native/android` answers a browser too. What somebody may see is decided by
  the session, as everywhere else.

It is a path, and not something the server works out from the request,
because a path is true everywhere: with `android.remote` the pages come from
your deployment, which cannot trust a header saying what is asking. There the
Android package opens the hosted address at `start.android`:
`https://app.example.com/_native/android`.

## Make it feel native

A package is an Android application or a Windows application. The website is
`src/app/`. Every screen under `src/native/android/` and
`src/native/desktop/` looks, feels and behaves like the platform it runs on, and
nothing on it gives itself away as a web page: no site header, no text that
selects under a long press, no browser menu on a right-click, no hover a finger
cannot do. That is the rule for whoever adds a screen, and for a coding agent
it is the default — a native screen is never "the website at a smaller width".

Three layers carry it:

| Layer | What it does | What you do |
| --- | --- | --- |
| The bridge, in every package | Turns off what the WebView does as a browser: its own right-click menu (text fields and selected text keep cut, copy and paste), dragging a link or an image out of the window, and a Ctrl-, Shift- or middle-click opening another window. On Windows, also the browser's keys: F5, Ctrl+R, Ctrl+P, Ctrl+S, Ctrl+F, F3, Ctrl+G, Ctrl+U, Ctrl+J, Ctrl+H, F7 and Ctrl with `+`, `-` or `0`. The shell turns zoom by Ctrl and the wheel off. | Nothing. A page that gives one of these a meaning of its own — its own context menu, Ctrl+S to save, Ctrl+F to search its list — handles the event and calls `preventDefault()`, and the bridge leaves it alone. |
| The tree's stylesheet, `public/css/android.css` or `public/css/desktop.css` | Written by `cargo rahti generate native-routes` and linked by the tree's root layout after the project's own: the system's light or dark (`color-scheme`), the system typeface, no text selection outside fields, no link or image drag. Android adds no tap flash and `touch-action: manipulation`; Windows adds the arrow pointer. | It is yours. Content a reader may copy opts back in with `user-select: text` (Tailwind: `select-text`). |
| Your pages | Everything in the checklists below. | Build to them. |

The stylesheet applies in the browser too, so the browser check above shows the
look. The bridge's defaults exist only in a package: check a right-click and
the browser keys on a Windows build.

### Android

Look:

- The system typeface and the system's light or dark. A theme of the
  application's own is a setting inside it, and starts from the system's.
- Touch targets at least 48 by 48 pixels, body text 16 pixels, content edge to
  edge: full-width lists and rows, not cards in a website's grid.
- A top bar with the screen's title, and `NativeNavigation` at the bottom for
  three to five top-level destinations.
- None of the website's furniture: no site header or footer, breadcrumbs,
  "back to top", cookie banner, or a control that only appears on hover.

Feel:

- A press answers with `:active` (Tailwind `active:`), never with hover alone.
- A choice opens a `Sheet` or `Drawer` from the bottom; a confirmation is an
  `AlertDialog` or `invoke("confirm")`, not a centred web modal.
- Moving between screens is PulsePoint navigation inside the tree, never a full
  page load; a slow screen has a `loading.rs`.
- Lists and feeds have pull to refresh (`data-rahti-pull-to-refresh`).
- A form field says what it holds — `type`, `inputmode`, `autocomplete`,
  `enterkeyhint` — so the right keyboard opens.

Behaviour:

- Back closes what is open, then goes back a screen. An overlay of your own
  owns a history entry while open.
- What the operating system shows — notifications, toasts, haptics, sharing,
  confirmations — goes through `window.rahtiNative`, with the web fallback.
- A link to another site opens the user's browser, so a screen links away only
  on purpose.
- What has to survive a restart is in a cookie or on the server.

### Windows

Look:

- The system typeface (Segoe UI) and the system's light or dark.
- Desktop density: controls about 32 pixels high, 14-pixel text, several panes
  (`Resizable`), dense tables, a sidebar or an icon rail (`NativeNavigation`)
  or a menu bar (`Menubar`).
- None of the website's furniture, as on Android.

Feel:

- The arrow pointer over controls, hover states (a mouse hovers), and a visible
  focus ring (`:focus-visible`).
- Every action is reachable from the keyboard: Tab order, Enter to submit,
  Escape to close, and shortcuts for what is done often (Ctrl+N, Delete, F2),
  declared on `keydown` with `preventDefault()` and shown beside the command in
  its menu.
- A right-click on an item opens the application's own `ContextMenu`, or
  nothing; never the browser's.
- Menus are `DropdownMenu` and `Menubar`; a form in a `Dialog`.

Behaviour:

- A confirmation or a message is `invoke("confirm")` or `invoke("alert")`, the
  system's dialog; a notification is `invoke("notify")`.
- The application is one window. A link to another site opens the user's
  browser.

## `native/` is yours

`init` writes a Tauri shell and then stays out of it. It records a hash of each
generated file; a file whose hash still matches is regenerated, and one you
have **edited** is left alone and reported. `--force` takes an edited file
back, and does not keep what it replaces.

The shell is a separate cargo package, deliberately outside your workspace
(`exclude = ["native"]` in the project's `Cargo.toml`). It is the only package
in a Rahti project that depends on Tauri, so `cargo check --workspace`,
`cargo test --workspace` and `cargo build` never resolve a native dependency.

The generated icons are the **Rahti mark** — a real icon set, at every size
Windows and Android ask for, so a first build looks like an application rather
than a blank square. It is still not *your* mark, and `doctor` warns until you
replace it with

```bash
cargo rahti native icon path/to/logo.svg
```

which rewrites the whole set from one square PNG or SVG. `--background '#0a2540'`
sets the colour behind the Android adaptive icon, which is white by default.

Use this rather than `cargo tauri icon`, which it calls for the drawing. Android
shows the central 72dp of a 108dp adaptive layer through a mask, and Tauri draws
the layer edge to edge, so launchers cut off whatever is near the edges of the
logo. `icon` keeps the artwork inside the safe zone, and writes only the files
this shell uses.

The Android half matters more than it looks. `cargo tauri android init` writes
a project whose `res/mipmap-*` already holds the project template's own
launcher icon, and nothing copies `native/icons/` over it — so an Android build
would wear the template's robot no matter what is in `icons/`. `cargo rahti
native` copies the icons in on every Android build, and removes the template's
file for the same resource name, because two files claiming one name is an
`aapt2` failure rather than a preference.

## Where a packaged application keeps things

Installed applications cannot assume the repository root is the working
directory, and cannot write to their installation directory at all.

| | Windows | Android |
| --- | --- | --- |
| data | `%LOCALAPPDATA%\<identifier>` | internal files directory |
| config | `%APPDATA%\<identifier>` | `<files>/config` |
| cache | `%LOCALAPPDATA%\<identifier>\cache` | cache directory |

The database, uploads, logs and the session key are **data**. Spilled upload
parts and scratch files are **cache**, because the operating system may delete
a cache directory when the device is short of space and a spilled part exists
for one request.

`RAHTI_PUBLIC_DIR` and `RAHTI_SPILL_DIR` are set to the resolved paths before
the router is built.

`rahti_native::AppPaths::resolve(identifier)`, which works the directories out
from the environment rather than being handed them by Tauri, takes four
variables first where they are set: `RAHTI_NATIVE_DATA_DIR` (data),
`RAHTI_NATIVE_CONFIG_DIR` (config), `RAHTI_NATIVE_CACHE_DIR` (cache) and
`RAHTI_NATIVE_RESOURCE_DIR`, where the package's read-only files were
installed. They are how a test runs a native startup against a temporary
tree instead of the real one. The generated shell asks Tauri for its
directories and reads none of them.

### Static assets

**Your `public/` is compiled into the executable**, and written out to
application storage on first launch.

That is not the obvious design, and the obvious one does not work. Tauri's
bundler does copy declared resources into an Android package — into the APK's
`assets/`, which is a zip entry rather than a file — and `resource_dir()` on
Android returns the string `asset://localhost/`. It is a URI, not a directory:
`ServeDir` pointed at it serves nothing. An application built that way starts,
binds its port, opens its window, and 404s every stylesheet and the whole
PulsePoint runtime. Reading the zip instead would mean the Android
AssetManager, which means JNI in what is otherwise platform-neutral code.

Embedding sidesteps all of it, and one code path then serves both platforms.
It costs the size of `public/` in the binary.

An upgrade replaces the staged tree whole — a stale `pp-reactive-v2.min.js`
beside a current `main.js` fails in ways nothing explains — and touches nothing
else: the staged tree is a subdirectory of the data directory, and the
database, the uploads and the key are its siblings.

A **Windows debug** build serves your project's own `public/` directly, so a
stylesheet edit is visible without a rebuild. Android cannot reach that host
path; its debug build uses the embedded tree and `native dev` rebuilds and
redeploys it after an asset edit. A content fingerprint replaces the staged
tree even when the application version did not change. A release package never
looks at the host path and so never depends on the machine that built it.

### Android and cleartext

Android refuses cleartext HTTP by default, and Tauri's generated project sets
`usesCleartextTraffic="false"` for release builds — right for Tauri, which
serves through an asset protocol, and wrong for Rahti, which serves itself over
`http://127.0.0.1`.

So `cargo rahti native` writes a network security config into the generated
Android project and points the manifest at it. Cleartext stays refused for
every host except the loopback addresses the embedded server binds — narrower
than flipping the manifest flag, which would have permitted it everywhere.

It is reapplied on every Android build, because `gen/android` is regenerated
rather than reviewed.

### Android and the status bar

Android 15 draws every application targeting API 35 or later edge to edge,
and Tauri's generated activity asks for it as well, so a WebView left alone
sits under the status bar: a page's header lands beside the clock and the
battery, and a tap there reaches the system, not the page. Android System
WebView does not report that area to an ordinary page through
`env(safe-area-inset-top)`, so CSS cannot fix it.

Every Android build therefore pads the activity's content by the system bars,
the display cutout and the keyboard, in `MainActivity.kt` inside the generated
project. The page gets exactly the area it can use, and a form field the
keyboard would cover scrolls into view as it does in a browser. An activity
the tool does not recognise is reported with the code to add, not edited.

The window shows behind those bars, in the launch screen's colour (below), and
the clock and battery icons are drawn dark or light to be readable on it.

### Android and the launch screen

Android draws a window the moment the launcher is tapped, long before a WebView
has a page to show. Left alone that window is white, then the WebView is blank,
then the page arrives. So every Android build installs a launch screen: the
application's icon on a plain colour, kept on top until the first page has
painted, then faded once.

It is on without being asked for. The colours are the only thing to set:

```json
"android": {
  "minSdk": 24,
  "splash": { "background": "#0a2540", "backgroundDark": "#06121f" }
}
```

`background` is `#ffffff` and `backgroundDark` is `#121212` unless you say
otherwise; each is six hex digits. The icon is your launcher artwork, drawn
large as `native/icons/android/drawable-nodpi/rahti_launch_icon.png`, so
`cargo rahti native icon` changes the launcher and the launch screen together.

The launch screen never waits more than ten seconds, whatever the page does.

`"splash": { "enabled": false }` turns it off, and the next build takes it out.
A launcher activity that already names a theme of its own is reported, not
edited.

### Android and the Back button

The system Back button and the Back gesture walk the WebView's history, the
same history the browser's Back button walks: each press goes to the previous
entry, and a press with nothing left to go back to leaves the application.
The package adds nothing on top.

So a part of a page that Back should close — a drawer, a sheet, a menu — has
to own a history entry while it is open. It pushes one on the page's own URL
when it opens, closes when a `popstate` takes the page back off it, and takes
its entry back off when it is closed any other way. PulsePoint does not fetch
the page again for an entry of the document already on screen, so the page
stays mounted. The rahti-ui `Dialog`, `AlertDialog`, `Sheet` and `Drawer`
work this way.

### Android and downloads

An Android WebView drops a download unless the application gives it somewhere
to go, and Tauri's generated one does not: left alone, a link with `download`
on it, or a response sent as an attachment, works in a browser and in the
Windows package and does nothing on a phone.

Every Android build therefore wires downloads up. The file is fetched from the
application's own server, with the WebView's cookies, and saved to the device's
Downloads; a short message says so. Before Android 10 it is saved to the
application's own Downloads folder, which needs no storage permission.

Three limits follow from how a WebView reports a download:

- It is fetched again with a `GET`. A file produced by a `POST` needs a link
  the server can answer twice.
- Only the application's own origin is fetched. A link to anywhere else opens
  in the user's browser, which downloads it.
- A `blob:` or `data:` URL made in the page is not saved. Serve the file from
  a route instead.

It is not a native command: a page cannot say where a file goes.

### The database

`database.mode` decides, and the default is `sqlite-local`: a SQLite file in
application storage, reached through an absolute `DATABASE_URL` created on
first launch.

A project on PostgreSQL or MySQL sets `remote`, and its `DATABASE_URL` is never
rewritten to a local SQLite file: that would start the application against an
empty database that looked like a working one.

A packaged application reads no `.env`, though, so where a `remote`
`DATABASE_URL` comes from depends on the build.

**A development build** takes it from the project's `.env`, along with any
other name in `development.env`:

```json
"database": { "mode": "remote" },
"development": { "env": ["STORAGE_API_KEY", "APP_TIMEZONE"] }
```

The list holds names, never values. The generated `build.rs` copies those lines
into `OUT_DIR` for the debug profile, and `apply_development_env` puts them in
the environment before `initialize_application` runs. `AUTH_SECRET` and the
variables the shell sets itself are refused. Editing the list and re-running
`init` is how the shell learns it, and an edited `build.rs` needs `--force`.

On Android, `localhost` is the device. `cargo rahti native dev` runs
`adb reverse` for a database on this machine, on every attached device. A debug
package installed some other way uses a forwarded port if it finds one, and
otherwise reaches an emulator's host at `10.0.2.2`. A phone needs the port
forwarded by hand:

```text
adb reverse tcp:5432 tcp:5432
```

Those values are in the debug package, so do not hand one to anybody.

**A release build** carries none of them, and must not: anything in a package
can be read back out of it, and a database password in a public installer is
full access for everyone who downloads it. So a `remote` release starts with no
database at all, and `doctor --release` says so. Its backend has to be hosted on
a public address.

### A hosted application on Android

Once the backend is hosted, the Android package can simply open it:

```json
"android": { "minSdk": 24, "remote": "https://app.example.com" }
```

With `remote` set, an Android build runs no embedded server. It opens the
hosted application in the WebView, which is the same pages, the same sessions
and the real database. The address is `https` and nothing else: Android refuses
cleartext to everything but the loopback server, and a session over `http` is
one anybody on the network can read.

**It starts on a page that can say "can't connect".** A phone is offline more
often than a desktop, and a WebView pointed at an address that does not answer
shows its own error page. So the window opens on the bundled `native/dist/`
start page, which asks the address whether it answers:

- it answers: the page goes there, and Back from the application leaves it;
- it does not: the page says so, with a **Try again** button, and tries again by
  itself when the network returns and every ten seconds until it does.

The launch screen stays up across the start page, so a launch with a
connection is the splash and then the application, not a spinner in between.

The start page is yours, like the rest of `native/`: its words are in
`dist/index.html` and its look in `dist/start.css`.

What this does not cover is a page that fails to load *later*, once the
application is open. The WebView shows its own error page for that, and a
service worker in the application is the way to replace it.

**The hosted pages get no native command.** They are served by a deployment,
not by this package, so the capability file grants that origin nothing and
`window.rahtiNative.has(...)` answers `false` for everything: a page takes its
web fallback. Links to other sites still open in the phone's browser, downloads
are still saved, and pull to refresh still works where a page asks for it.

Windows is unaffected and keeps running the application inside the package.

With `start.android` set, the address opened is `remote` followed by it, so the
hosted application shows the phone its own tree as the embedded one would.

## The session key

`rahti::auth` signs its session cookie with `AUTH_SECRET`. A packaged
application has no `.env` to read one from, and must not have one: a key
shipped inside an installer is a key every installation can forge every other
installation's sessions with. Going without is not an option either —
`rahti::auth` invents one per process, so everyone is signed out at every
restart.

So the key is generated **on the device at first launch** and kept in
application storage, per installation.

- **Windows**: encrypted with DPAPI before it is written. The blob is readable
  by that user account on that machine and by nobody else.
- **Android**: in the internal files directory, which is the platform's own
  per-application sandbox. Keystore-backed encryption on top of that needs
  Kotlin and a plugin, and this is not one.

A key file that cannot be decrypted — a restored profile, a recreated account
— is replaced rather than fatal. The user is signed out; the application opens.

## Security

### The embedded server is a boundary

`127.0.0.1` is unreachable from the network and reachable by **every process on
the machine**. A packaged Rahti application listening there is a signed-in
session, an upload endpoint and a database, offered to all of them.

- The listener binds `127.0.0.1` and there is no API to bind anything else.
- The port is assigned by the operating system.
- `security.loopbackToken` (on by default) mints a token per launch. The shell
  opens `http://127.0.0.1:<port>/?__rahti_native=<token>`; the gate turns it
  into an `HttpOnly; SameSite=Strict` cookie and redirects to the clean URL.
  Everything after that carries the cookie because browsers carry cookies —
  pages, assets, `pp.rpc`, streaming responses, multipart uploads and the
  WebSocket handshake alike. Anything without it gets a bodyless 403.

  A cookie rather than a header is the whole design: a header can be attached
  to `fetch` and to nothing else, so a header scheme would allow rpcs and
  refuse the document.

  It is not authentication and does not replace CSRF. Rahti's own layers still
  answer "is there a session" and "did this call come from a page of ours".
- A release package sets `RAHTI_DEV=0` rather than inheriting it, so a
  developer with it exported cannot start a shipped application with its
  diagnostics endpoint and reload stream live.

### Content-Security-Policy

Served by the embedded server as a response header, because that is the only
policy a browser applies to a page on a `http://127.0.0.1` origin. `security.csp`
is the value; the copy in `tauri.conf.json` covers the shell's own placeholder
document.

The default permits no external source of anything, no `'unsafe-eval'` and no
inline script (`style-src` allows inline styles, which a `style` attribute
needs and which run nothing), and requires Trusted Types with the single
`pulsepoint` policy
— the same policy a web deployment sends. PulsePoint runs only the client
registry the application compiled, served from this origin, so injected markup
cannot run script and cannot load an attacker's file. An XSS here would reach
the native bridge, which is why the policy stays this strict: a `security.csp`
whose `script-src` has `'unsafe-eval'` or `'unsafe-inline'` is refused when the
configuration is read.

### The native command bridge

In a browser, an XSS is a stolen session. In a native shell it is a stolen
session **and** whatever the page can reach through the bridge. So the bridge
is an allowlist, and this is all of it:

| `invoke(...)` | `has(...)` | What it does |
| --- | --- | --- |
| `platform` | `platform` | Which operating system. |
| `app_version` | `app-version` | The installed version. |
| `app_data_dir` | `app-data-dir` | Where this installation keeps its data, for showing the user. |
| `open_external` | `open-external` | Hands an `http`, `https` or `mailto` URL to the user's own browser. |
| `choose_file` | `choose-file` | Opens the platform picker and returns what the user chose. |
| `alert` | `alert` | Shows a message in the operating system's own dialog. |
| `confirm` | `confirm` | Asks OK or Cancel in the operating system's own dialog, and returns which. |
| `notification_permission` | `notification-permission` | Whether notifications are allowed: `granted`, `denied` or `prompt`. Asks the user when told to. |
| `notify` | `notify` | Posts a notification, asking for the permission the first time. |
| `haptic` | `haptic` | A short vibration that answers a touch. Android only. |
| `toast` | `toast` | A line of text over the application that goes away by itself. Android only. |
| `share` | `share` | Opens the system share sheet with text, a link, or both. Android only. |
| `push_token` | `push-token` | This installation's push token, for the application's server to send to. Android only, and needs `native/google-services.json`. |

Nothing runs a program. Nothing reads a path the page names — `choose_file`
returns what a *human* selected, and that difference is the security model.
`open_external` refuses `file:`, `javascript:` and `data:`: on Windows a
`file:` URL opens whatever the extension is associated with, including
executables.

A link to anywhere else opens in the user's browser and the window stays where
it is. A privileged WebView that navigated to an external page would be running
somebody else's HTML with the bridge attached.

The bridge also handles authored `<a target="_blank">` links. A new WebView is
not supported consistently on Android and can be discarded on desktop, so an
external target is passed to `open_external`; a same-origin target stays in the
application's existing window. The source remains ordinary web markup and
keeps its normal new-tab behavior outside the native package.

Adding a command means three places, on purpose: a `#[tauri::command]` in
`native/src/lib.rs`, an entry in `rahti_native::commands()`, and a permission
in `native/capabilities/default.json`. Assume the page calling it has been
compromised, because it has to be safe in that case too.

## `window.rahtiNative` from a page

```rust
html! {
    <section>
        <button onclick={openDocs()}>"Documentation"</button>
        <script>r##"
            const native = window.rahtiNative;

            function openDocs() {
              const url = "https://example.com/docs";
              if (native && native.has("open-external")) {
                native.invoke("open_external", { url });
              } else {
                window.open(url, "_blank", "noopener");
              }
            }
        "##</script>
    </section>
}
```

**The same page has to work as a website.** `window.rahtiNative` is undefined
in a browser, and a page that assumed otherwise is a page your web deployment
breaks on. Every use is a capability check with a web fallback.

What the object has, and nothing else:

| Member | |
| --- | --- |
| `available` | `true`. The object exists only in a package. |
| `platform` | `"windows"` or `"android"`. |
| `version` | The installed application's version. |
| `has(capability)` | Whether this package offers it. Capability names use hyphens: `open-external`. Always `false` on an `android.remote` hosted page. |
| `invoke(command, payload)` | A promise. Command names use underscores: `open_external`. A name not on the allowlist is rejected before it reaches the shell. |

### What the user is shown natively

A WebView's own `alert` is a browser's, and a notification drawn in HTML is
gone when the window is. So the things an application shows a person the
operating system's way are part of every package: on without being asked for,
with no key, no account and nothing to install.

| Call | Payload | Returns | In a browser, fall back to |
| --- | --- | --- | --- |
| `invoke("alert", …)` | `{ message, title? }` | nothing, once it is dismissed | `window.alert(message)` |
| `invoke("confirm", …)` | `{ message, title? }` | `true` for OK | `window.confirm(message)` |
| `invoke("notification_permission", …)` | `{ request? }` | `"granted"`, `"denied"` or `"prompt"` | `Notification.permission` |
| `invoke("notify", …)` | `{ title, body? }` | `true` when it was posted, `false` when the user has not allowed it | `new Notification(title, { body })` |
| `invoke("haptic", …)` | `{ kind? }`: `light`, `medium`, `heavy`, `success`, `warning`, `error`, `selection` | nothing | `navigator.vibrate(10)` |
| `invoke("toast", …)` | `{ message, long? }` | nothing | the application's own toast component |
| `invoke("share", …)` | `{ text?, url?, title? }`, at least one of `text` and `url` | nothing: where it went is the person's business | `navigator.share({ text, url })` |

```javascript
const native = window.rahtiNative;

async function removeOrder(id) {
  const message = "Delete this order? This cannot be undone.";
  const sure = native && native.has("confirm")
    ? await native.invoke("confirm", { message, title: "Delete order" })
    : window.confirm(message);
  if (sure) await pp.rpc("delete_order", { id });
}

async function orderReady(order) {
  if (native && native.has("notify")) {
    await native.invoke("notify", { title: "Order ready", body: order.summary });
  }
}
```

- **A dialog's title defaults to the application's name**, and `message` and
  `title` are cut to a readable length before they are shown.
- **`notify` asks for the permission itself**, the first time it is called, so
  one call is the whole of it. Call it when there is something to say, not at
  launch: an application that asks before it has shown why is refused, and
  Android stops asking once it has been. `notification_permission` with `request: true`
  asks at a moment the page chooses instead, such as when somebody turns
  reminders on.
- **`haptic`, `toast` and `share` are offered on Android only.** `has(...)`
  is `false` for each in a Windows package, and the page takes its fallback.
- **`share` takes a link `open_external` would take**: `http`, `https` or
  `mailto`. Anything else is refused, and the page is never told which
  application the person chose.
- **A notification's small icon is a bell.** Android draws that icon as a
  silhouette, so the launcher icon would come out as a filled square. Put your
  own at `native/icons/android/drawable/rahti_notification.xml` (a vector) or
  `.png` (white on transparent) and the bell is not written.
- **These are posted by the device while the application runs.** A message
  from a server to an application that is closed is push: see "Push
  notifications on Android".

They are safe for a page that has been compromised in the way the rest of the
allowlist is: the text is the page's and may mislead, so nothing acts on what
a dialog said and the page learns one boolean. The plugins behind them are
called from the shell's Rust, and `capabilities/default.json` grants a page
none of their own commands.

What is deliberately not here, because a web page already has it: copying to the clipboard (`navigator.clipboard.writeText`),
whether the device is online (`navigator.onLine`), and choosing a file to
upload (`<input type="file">`).

### Push notifications on Android

Push is the one thing here that needs an account, because a message to a
closed application travels through Google's service. So it is off until the
project has the one file that account gives it, and on from the build after:

1. In the Firebase console, add an Android application whose package name is
   the `identifier` in `rahti.native.json`, and download its
   `google-services.json`.
2. Put it at `native/google-services.json`.
3. Build. Nothing else is configured, and nothing is installed by hand.

The build then adds the Google services Gradle plugin and Firebase Messaging
to the generated project, and takes them out again when the file is removed.
`cargo rahti native doctor` reports `android push` as on or off, and names a
file whose package name is not this application's before Gradle does.

```javascript
const native = window.rahtiNative;

async function turnRemindersOn() {
  if (!native || !native.has("push-token")) return;
  const allowed = await native.invoke("notification_permission", { request: true });
  if (allowed !== "granted") return;
  const token = await native.invoke("push_token");
  await pp.rpc("save_push_token", { token });
}
```

- **`push_token` returns this installation's token**, a string the
  application's server keeps beside the user and sends to. It changes when
  the application is reinstalled or its data is cleared, so save it on each
  sign-in rather than once.
- **Without the file it is an error that says so**, not a missing command, so
  a page that calls it catches the rejection.
- **A message with a `notification` part is shown by Android itself** while
  the application is closed or in the background, under the bell above, and
  tapping it opens the application.
- **While the application is open, a pushed message shows nothing.** That is
  Firebase's behaviour, and the person is already looking at the
  application: tell the page over its own socket and call `notify` or `toast`
  there.
  Sending is the server's half: it is a request to Firebase Cloud Messaging's
  HTTP API with a service-account credential, which belongs in the server's
  environment and never in `native/`.
- **`google-services.json` identifies the Firebase project and is not a
  signing secret.** It is your file, this tool never writes it, and whether
  it is committed is your decision.
- **It is not offered to an `android.remote` hosted page**, which is granted
  no command at all.

### Pull to refresh

A WebView has no pull-to-refresh of its own, and a package does not turn one on
everywhere: a pull on a half-filled form would throw the form away. A page that
is a list, a feed or a dashboard asks for it, by marking the element that
scrolls:

```rust
html! {
    <main class="overflow-auto" data-rahti-pull-to-refresh>
        // the list
    </main>
}
```

Put it on `<body>` when the document itself scrolls. Pulling down from the top
shows the indicator, and letting go past it reloads the page. A drag that
starts inside a scrolled inner list is left to that list.

A page that would rather fetch its data again than reload handles the event:

```javascript
main.addEventListener("rahti:refresh", (event) => {
  event.preventDefault();                    // no reload
  event.detail.waitUntil(refreshView());     // the indicator spins until this settles
});
```

The attribute does nothing in a browser, where pull-to-refresh is the browser's
own. Add `overscroll-behavior-y: contain` to the element if the web deployment
should not have that either.

Pinch-zoom needs nothing: an Android WebView does not zoom a page unless the
application turns zoom controls on, and the shell does not.

### Why a global and not `pp.native`

Because a reactive block cannot see `pp.native`.

A component script runs as the function the client registry compiled for it,
and PulsePoint supplies the `pp` visible inside it. That `pp` is not
`window.pp`: `pp.state(...)` works there, and a property added to the global
`pp` is not visible. Attaching one and reading it back from a page returns
`undefined`.

Making `pp.native` work would put a packaging feature into the runtime every
application ships, packaged or not, and `pp`'s list of hooks and utilities is
closed. `window` *is* reachable from inside a component script, so the bridge
is a global, and it is the only one: there is no `pp.native`.

The bridge is a framework-owned script the shell injects before any page script
runs. PulsePoint's bundle is not edited, patched or wrapped.

## Build outputs

Every package a build produces is copied into one directory, and that is the
path the build prints, records and installs from:

```text
native/packages/
  windows/
    release/  myapp-1.2.0-x64-setup.exe     NSIS installer
              myapp-1.2.0-x64-en-US.msi     WiX installer
    debug/    myapp-1.2.0-x64-setup-debug.exe
  android/
    release/  myapp-1.2.0-universal.apk     every ABI, installs anywhere
              myapp-1.2.0-universal.aab     what Google Play takes
              myapp-1.2.0-arm64.apk         one ABI (`--abi`, `--device`)
    debug/    myapp-1.2.0-x86_64-debug.apk
```

Names are `<product>-<version>-<variant>[-debug].<ext>`: the product name
lowercased, the `version` from `rahti.native.json`, and the variant the
bundler built. A release Gradle could not sign keeps `-unsigned` in its name.
A rebuild of the same version replaces its file; an older version's stays
until you delete it. The directory ignores itself with its own `.gitignore`.

The bundlers' own directories are left as they are, because the next build
compares against them: Windows under Cargo's target directory (including a
`CARGO_TARGET_DIR` or `.cargo/config.toml` override), Android under
`native/gen/android/app/build/outputs`. Nothing needs to read them.

## Signing

Nothing about signing is in any committed file, and `native/.gitignore` refuses
keystores and certificates. Both platforms read it from the environment of the
build:

```text
RAHTI_NATIVE_WINDOWS_CERTIFICATE
RAHTI_NATIVE_WINDOWS_CERTIFICATE_PASSWORD

RAHTI_NATIVE_ANDROID_KEYSTORE
RAHTI_NATIVE_ANDROID_KEYSTORE_PASSWORD
RAHTI_NATIVE_ANDROID_KEY_ALIAS
RAHTI_NATIVE_ANDROID_KEY_PASSWORD
```

`doctor --release` checks them. Without the Android ones a release is signed
with this machine's own key (see below), and `build --target android --debug`
is signed with Android's debug key, which is what testing wants.

The two platforms get there differently, and the Android one is worth knowing
about. Tauri reads the Windows certificate from the environment, so those two
variables are simply passed through. It reads **no** signing key from the
environment on Android — its documented flow is to add a `signingConfigs` block
to the generated Gradle file by hand — so `cargo rahti native` does that wiring
for you on every Android build, writing the key's details to
`native/gen/android/keystore.properties`. That file is inside the generated
directory the shell's `.gitignore` excludes, and is named there as well.

This matters because the failure is silent: passing a keystore and assuming
Tauri picks it up produces a release that builds fine and is **unsigned**,
which Google Play refuses and which will not install.

A few things follow from that file being a Java properties file and from the
build owning it:

- Every value is escaped, so a password may contain `\`, `#`, `=`, `:`, `!`,
  spaces or non-ASCII characters and still reaches Gradle as written.
- A relative `RAHTI_NATIVE_ANDROID_KEYSTORE` is resolved against the directory
  the build runs from, and a keystore that is not there, or a missing password
  or alias, stops the build before anything compiles. `doctor --release` makes
  the same check.
- A build without the variables removes the file, so neither an earlier key nor
  its passwords outlive the variables that supplied them, and the Gradle
  signing configuration only applies when the file names a key.
- A release that comes out unsigned anyway is reported as a warning, in the
  output and in `native/.rahti/build.json`.

### Without a key of your own

Android installs nothing unsigned, so a release build never comes out
unsigned. With no `RAHTI_NATIVE_ANDROID_KEYSTORE` set, it signs with this
machine's release key for the application, and makes that key the first time:

```text
Windows  %APPDATA%\rahti-native\keys\<identifier>\
macOS    ~/Library/Application Support/rahti-native/keys/<identifier>/
Linux    $XDG_DATA_HOME (or ~/.local/share)/rahti-native/keys/<identifier>/
```

`RAHTI_NATIVE_KEY_DIR` replaces the `…/rahti-native/keys` part. The folder holds
`release.jks` and `release-key.json` with the alias and the generated
passwords; it is outside the project, so it is never committed. The build says
which key signed, and `native/.rahti/build.json` records it under `signing`.

**Back that folder up.** Every update to an installed application has to be
signed with the key that signed the first install, so the key is made once and
never replaced; a folder holding one of the two files and not the other stops
the build rather than being overwritten. On Google Play it is your upload key.
To build on another machine, copy the folder there, or point the
`RAHTI_NATIVE_ANDROID_*` variables at it.

## Shutdown

The host owns it. Ctrl+C is not involved: a packaged GUI never receives one and
Android's lifecycle has nothing like it.

On exit the shell fires Rahti's shutdown broadcast — which ends the dev event
stream and every open socket, because a graceful shutdown would otherwise wait
for connections that were never going to close — then stops accepting and waits
a bounded five seconds for what is left. The host then calls
`rahti::jobs::finish_shutdown()` through the application re-export to stop
schedulers and drain background queues. Dropping the server handle without a
shutdown also stops it, which is the Android case: the operating system can
destroy the process without giving anything a chance to run.

## What native packaging does not give you

Dialogs and notifications posted by the device are included: see "What the
user is shown natively". Background services, exact alarms, home-screen
widgets, biometrics, sending a push message (receiving one is in "Push
notifications on Android"), system tray, global
shortcuts, registry access and Windows Hello are **not** included and are not
automatic. Each needs an optional Tauri plugin
or platform code, added to `native/` — which is yours — and each is a native
capability to be designed with the allowlist rules above in mind.

# Native Web APIs

A component's `<script>` is plain browser JavaScript. `html!` wraps it,
unchanged apart from its `@{…}` values, in a function in `/_rahti/client.js`
that runs in the page's own global scope. It is not a sandbox: `window`,
`document`, and `navigator` are the objects every other script on the page
sees, and DevTools show the script inside that function. Every web
API the browser ships is therefore available to a component directly:

- **WebGPU** (`navigator.gpu`) — GPU rendering and compute: large charts,
  simulations, image and video processing, in-browser ML inference;
- **Canvas 2D / WebGL** — drawing, charts, image processing;
- **Web Workers / OffscreenCanvas** — parsing, number crunching, or rendering
  off the main thread;
- **WebAssembly** — native-speed modules compiled from Rust, C, or Go;
- **Web Audio**, **media capture**, and **WebRTC** — synthesis, camera,
  microphone, screen share, calls;
- **IndexedDB / Cache Storage** and the **Intersection / Resize / Mutation
  observers**;
- **Web Serial / WebUSB / WebHID / Web Bluetooth**, plus Clipboard,
  Notifications, File System Access, and Geolocation.

PulsePoint wraps none of them, and none needs a wrapper: do not invent
`pp.gpu`, `pp.worker`, or similar. When a task needs heavy or hardware-backed
work, write the browser API inside the component that owns it. Do not declare
the task out of reach, add a second frontend framework, or push per-frame work
through `pp.state`.

The parts divide the work:

| Job | Use |
| --- | --- |
| Data from the server | `#[rpc]` + `pp.rpc`, `TypedRpcStream<T>`, `#[socket]` + `pp.socket`, or `@{value}` for the first render |
| Values the markup shows | `pp.state` — a change re-renders the owning component and updates only the DOM nodes that differ |
| Handles to browser objects | `pp.ref` — devices, buffers, contexts, workers, audio graphs, streams; a ref change never re-renders |
| Acquire, feed, release | `pp.effect` — create on mount, push new state in when it changes, dispose in the cleanup |
| The heavy work | the browser API itself — shaders, threads, codecs, and hardware run at native speed, outside PulsePoint |

A WebGPU chart fed by an rpc. The server renders the first series into the
page, and each click asks for a new one:

```rust
use crate::rahti::{Html, html, rpc};

fn series(points: u32, phase: f32) -> Vec<f32> {
    (0..points.clamp(8, 512))
        .map(|i| 0.5 + 0.4 * (phase + i as f32 / 6.0).sin())
        .collect()
}

#[rpc]
pub async fn gpu_series(points: u32, phase: f32) -> Vec<f32> {
    series(points, phase)
}

pub async fn page() -> Html {
    let initial = series(48, 0.0);
    html! {
        <section>
            <canvas pp-ref={canvas} width="640" height="240"></canvas>
            <button onclick={load()}>"Refresh"</button>
            <p hidden={gpuSupported}>"WebGPU is unavailable; drawing with Canvas 2D."</p>
            <script>r##"
                const canvas = pp.ref(null);
                const gpu = pp.ref(null);                // device, pipeline, buffers: never state
                const [series, setSeries] = pp.state(@{initial});
                const [ready, setReady] = pp.state(false);
                const gpuSupported = !!navigator.gpu;

                // Acquire the GPU once; release it on unmount.
                pp.effect(() => {
                    if (!navigator.gpu) { setReady(true); return; }
                    let cancelled = false;
                    initGpu(canvas.current).then((g) => {
                        if (cancelled) return g?.device.destroy();
                        gpu.current = g;
                        setReady(true);
                    });
                    return () => {
                        cancelled = true;
                        gpu.current?.device.destroy();
                        gpu.current = null;
                    };
                }, []);

                // Every new series: write it to a GPU buffer and draw.
                pp.effect(() => {
                    if (!ready) return;
                    gpu.current ? drawGpu(gpu.current, series) : draw2d(canvas.current, series);
                }, [series, ready]);

                async function load() {
                    const values = await pp.rpc("gpu_series", { points: 64, phase: Math.random() * 6.28 });
                    setSeries(values);
                }

                // Plain WebGPU and Canvas code, declared in this script so the
                // names above resolve: navigator.gpu.requestAdapter(),
                // adapter.requestDevice(), canvas.getContext("webgpu"), a render
                // pipeline, device.queue.writeBuffer(...), a render pass.
                /** @typedef {{ device: { destroy(): void } }} Gpu */
                /**
                 * @param {HTMLCanvasElement} canvas
                 * @returns {Promise<Gpu | null>}
                 */
                async function initGpu(canvas) { /* … */ return null; }
                /**
                 * @param {Gpu} g
                 * @param {number[]} values
                 */
                function drawGpu(g, values) { /* … */ }
                /**
                 * @param {HTMLCanvasElement} canvas
                 * @param {number[]} values
                 */
                function draw2d(canvas, values) { /* … */ }
            "##</script>
        </section>
    }
}
```

A continuous animation belongs to the browser's frame loop, not to the render
cycle; state only starts and stops it:

```javascript
const frame = pp.ref(0);
const [running, setRunning] = pp.state(true);

pp.effect(() => {
    if (!running) return;
    let id = requestAnimationFrame(function tick(t) {
        frame.current += 1;             // a ref: no render per frame
        renderFrame(gpu.current, t);    // the GPU does the per-frame work
        id = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(id);
}, [running]);
```

## Workers

A worker's script URL is a Trusted Types sink: under Rahti's default CSP,
`new Worker("/js/parse-worker.js")` throws `This document requires
'TrustedScriptURL' assignment`. The application owns a small policy that
admits only its own worker scripts, published once from a module the root
layout loads before `/js/main.js`:

```javascript
// public/js/workers.js — <script type="module" src=@{rahti::asset("/js/workers.js")}></script>
const policy = globalThis.trustedTypes?.createPolicy("workers", {
    createScriptURL(url) {
        const parsed = new URL(url, location.origin);
        if (parsed.origin !== location.origin || !parsed.pathname.startsWith("/js/workers/")) {
            throw new TypeError(`not a worker script: ${url}`);
        }
        return parsed.href;
    },
});
/** @param {string} url */
globalThis.workerUrl = (url) => policy ? policy.createScriptURL(url) : url;
```

```typescript
// public/js/workers.d.ts
interface Window {
    workerUrl(url: string): string | TrustedScriptURL;
}
```

Name the policy in the CSP's `trusted-types` directive — `trusted-types
pulsepoint workers` — through `rahti::security::configure` (see
`security-middleware.md`); every other directive stays as it is. A browser
without Trusted Types takes the plain string.

A worker then takes data from the server and hands its answer back to state:

```javascript
const worker = pp.ref(null);
const [result, setResult] = pp.state(null);

pp.effect(() => {
    const w = new Worker(window.workerUrl("/js/workers/parse.js"), { type: "module" });
    w.onmessage = (event) => setResult(event.data);
    worker.current = w;
    return () => w.terminate();
}, []);

async function analyze() {
    worker.current.postMessage(await pp.rpc("export_rows"));
}
```

### A Service Worker

A page that opens without the network needs a worker served from the root,
`public/sw.js`: a worker answers only for URLs under its own. Its URL is a
Trusted Types sink too, so admit `/sw.js` in the policy above and register it
once, from `public/js/app.js`:

```javascript
if ("serviceWorker" in navigator) {
    navigator.serviceWorker.register(window.workerUrl("/sw.js")).catch(console.error);
}
```

It answers for every request of the site, so what it keeps decides whether a
deploy or an edit is ever seen:

```javascript
// public/sw.js
const CACHE = "app-v1";

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (event) => {
    const { request } = event;
    const url = new URL(request.url);
    if (request.method !== "GET" || url.origin !== location.origin) return;
    if (url.pathname.startsWith("/__rahti/")) return;
    event.respondWith(answer(event, request, url));
});

async function answer(event, request, url) {
    const cache = await caches.open(CACHE);
    const version = /^\/_rahti\/v\/[^/]+\//.exec(url.pathname)?.[0];
    if (version) {
        const kept = await cache.match(request);
        if (kept) return kept;
        // The first file of a new deploy: the last one's are done with.
        for (const old of await cache.keys()) {
            const path = new URL(old.url).pathname;
            if (path.startsWith("/_rahti/v/") && !path.startsWith(version)) await cache.delete(old);
        }
    }
    try {
        const fresh = await fetch(request);
        const rule = fresh.headers.get("cache-control") ?? "";
        if (fresh.status === 200 && !/private|no-store/.test(rule)) {
            event.waitUntil(cache.put(request, fresh.clone()));
        }
        return fresh;
    } catch (offline) {
        const kept = await cache.match(request);
        if (kept) return kept;
        throw offline;
    }
}
```

- **Cache first only for `/_rahti/v/<version>/…`**, whose URL changes with its
  content. Every other URL is asked of the server first; from the cache it
  would be the old page or file for ever.
- **Never keep a `private` or `no-store` response.** The Cache API ignores
  `Cache-Control`, and a signed-in person's page kept there is shown to
  whoever uses the browser next.
- **Leave RPCs, streams and sockets alone.** They are not `GET`, and a call
  that fails offline has to reach the page's `catch`. Keep what someone wrote
  in IndexedDB and send it on the window's `online` event.
- **`/__rahti/…` is the development server's.** A worker that answers for it
  stops live reload.

## Third-Party Libraries

Any library that runs in a browser runs in a component. Vendor it under
`public/js/`, load it with `import()` inside an effect, give it the element
from a ref, and destroy it in the cleanup:

```javascript
pp.effect(() => {
    let cancelled = false;
    /** @type {{ destroy(): void } | null} */
    let chart = null;
    import('/js/vendor/chart-lib.js').then(({ Chart }) => {
        if (cancelled) return;
        chart = new Chart(host.current, { data: points });
    });
    return () => { cancelled = true; chart?.destroy(); };
}, []);
```

## DOM Ownership for Games, Three.js and Widgets

Give an integration a dedicated element through `pp-ref`, and decide one
owner for every attribute and every subtree:

- **A library-sized canvas:** `<canvas pp-ref={canvas}></canvas>`. When the
  renderer sets the drawing-buffer `width` and `height`, leave them out of
  the template: a re-render removes only attributes the previous render
  wrote, so the renderer's values survive. An attribute the template renders
  stays the template's — the next render may overwrite it — so a library
  cannot take over a bound `width`, `class` or `style` by changing it. Put
  template layout styles on a wrapper.
- **Library-built DOM:** `<div pp-ref={host}></div>`. An element with a ref
  and **no authored children** keeps the children a library inserts — a
  terminal, an editor, a map, a chart — across every re-render. Keep the host
  literally empty: no text, no whitespace children, no bindings, no
  `pp-for`, no nested component. Put loading and error text beside it.
- **First-party UI** stays PulsePoint markup beside the host: controls,
  labels, lists and forms with `on*` handlers and `pp.state`. Never scan or
  rebuild it imperatively.

Preservation lasts while the element is retained. Removing it, changing its
key, or navigating away disposes the component, so destroy the widget, stop
frame loops, disconnect observers and release GPU resources in the cleanup.

A function the integration keeps — a frame tick, a library's `onChange`, a
socket's `onMessage` — is a plain function, handed over in a `pp.effect`
whose dependencies are the state and props it reads, and taken back in that
effect's cleanup. When one of them changes, the cleanup removes the old
function and the effect hands over a new one that reads the new values.
Keep the expensive setup — loading the library, creating the renderer — in
its own `[]` effect, so a change re-subscribes the function and never
rebuilds the widget:

```javascript
const host = pp.ref(null);
const editor = pp.ref(null);
const [ready, setReady] = pp.state(false);
const [text, setText] = pp.state("");

// Create once; destroy on unmount.
pp.effect(() => {
    let cancelled = false;
    import('/js/vendor/editor.js').then(({ Editor }) => {
        if (cancelled) return;
        editor.current = new Editor(host.current);
        setReady(true);
    });
    return () => { cancelled = true; editor.current?.destroy(); editor.current = null; };
}, []);

// Hand the library a listener that reads this render's `pp.props`.
pp.effect(() => {
    const e = editor.current;
    if (!ready || !e) return;
    /** @param {string} value */
    const changed = (value) => {
        setText(value);
        pp.props.onChange(value);
    };
    e.on('change', changed);
    return () => e.off('change', changed);
}, [ready, pp.props.onChange]);
```

Positions, frame times and engine handles live in refs; only labels and
meaningful UI changes go in state.

### Offering Methods to Other Code

A component that owns a widget offers its one-time commands — download,
zoom, play — with `pp.imperativeHandle` (see "Imperative Handles" in
`pulsepoint-hooks.md`). Each method is on the ref its caller passes and on
the component's own element, so plain JavaScript and another library can
call it too: `document.querySelector("x-chart").download()`.

```rust
use crate::rahti::client::Prop;
use crate::rahti::serde_json::Value;

#[component]
pub fn Chart(handle: Option<Prop<Value>>) -> Html {
    html! {
        <div class="chart">
            <div pp-ref={host}></div>
            <script>r##"
                const host = pp.ref(null);
                const chart = pp.ref(null);
                pp.effect(() => {
                    // Create the chart into host.current here; destroy it in the cleanup.
                }, []);
                pp.imperativeHandle(pp.props.handle, () => ({
                    download: () => chart.current?.exportPng(),
                }), []);
            "##</script>
        </div>
    }
}
```

A method named like a member the element already has (`focus`, `click`,
`remove`) stays on the ref only and is reported with `[PP-ERROR]`; name it
for what it does.

### Another Library's Custom Element

A hyphenated tag that is not a component — `<star-rating>`,
`<model-viewer>` — is another library's custom element, written as HTML.
Load its definition with `import()` in an effect, or with a
`<script type="module">` in the root layout's `<head>`. Its own prefix is
never `x-`, which names client components.

```rust
html! {
    <section>
        <star-rating value={stars} max={5} onrating-change={setStars(event.detail.value)}></star-rating>
        <p>{stars}" of 5"</p>
        <script>r##"
            const [stars, setStars] = pp.state(3);
            pp.effect(() => {
                import('/js/vendor/star-rating.js');
            }, []);
        "##</script>
    </section>
}
```

- A `{…}` binding on it is written as the library expects: a name the
  element defines is its property (`selected-item={item}` sets
  `selectedItem`), an object or a function is always a property, and any
  other value is the attribute, left out for `null`, `undefined` and
  `false`. A value is written again only when it changed.
- A name that is an `HTMLElement` property or a handler cannot carry a
  value; the runtime refuses it with `[PP-ERROR] <…> cannot be given "…" as
  a value`. Write it as a quoted attribute, or use a name of the element's
  own API.
- An element whose definition loads after the render is given the latest
  values when it upgrades.
- Its events are `on…` handlers, as on any element: `onchange={…}`, and
  `onrating-change={…}` for a `rating-change` event, hyphens included. The
  event's name is lowercase letters, digits and hyphens; an event named with
  a capital is listened for in `pp.effect` on a `pp-ref`, and removed in the
  cleanup.

### A Three.js Lifecycle

The vendored module sits at `public/js/vendor/three/three.module.js`. The
template renders an empty canvas inside a sized wrapper and a Pause button
beside it; the renderer owns the drawing-buffer size. One effect builds the
scene once; a second runs the frame loop, and its dependencies are what the
loop reads:

```rust
html! {
    <section class="relative h-96">
        <canvas pp-ref={canvas} class="block h-full w-full"></canvas>
        <button onclick={setPaused(!paused)}>{paused ? "Resume" : "Pause"}</button>
        <p hidden={!error}>{error}</p>
        <script>r##"
            const canvas = pp.ref(null);
            const engine = pp.ref(null);
            const [ready, setReady] = pp.state(false);
            const [paused, setPaused] = pp.state(false);
            const [error, setError] = pp.state('');

            // Build the scene once; release it on unmount.
            pp.effect(() => {
                let cancelled = false;
                /** @type {ResizeObserver | null} */
                let observer = null;
                let dispose = () => {};
                (async () => {
                    try {
                        const THREE = await import('/js/vendor/three/three.module.js');
                        if (cancelled) return;
                        const renderer = new THREE.WebGLRenderer({ canvas: canvas.current });
                        const scene = new THREE.Scene();
                        const camera = new THREE.PerspectiveCamera(60, 1, 0.1, 100);
                        camera.position.z = 3;
                        const geometry = new THREE.BoxGeometry();
                        const material = new THREE.MeshNormalMaterial();
                        const mesh = new THREE.Mesh(geometry, material);
                        scene.add(mesh);
                        dispose = () => { material.dispose(); geometry.dispose(); renderer.dispose(); };
                        engine.current = { renderer, scene, camera, mesh };
                        observer = new ResizeObserver((entries) => {
                            const entry = entries[0];
                            if (!entry) return;
                            const { width, height } = entry.contentRect;
                            if (!width || !height) return;
                            renderer.setSize(width, height, false); // the renderer owns width/height
                            camera.aspect = width / height;
                            camera.updateProjectionMatrix();
                        });
                        observer.observe(canvas.current.parentElement);
                        setReady(true);
                    } catch (failure) {
                        if (!cancelled) setError(failure.message ?? 'The renderer is unavailable');
                    }
                })();
                return () => {
                    cancelled = true;
                    observer?.disconnect();
                    dispose();
                    engine.current = null;
                };
            }, []);

            // The frame loop reads `paused`: a change stops this loop and starts one that reads the new value.
            pp.effect(() => {
                const e = engine.current;
                if (!ready || !e) return;
                let frame = requestAnimationFrame(function tick(time) {
                    if (!paused) e.mesh.rotation.y = time / 1000;
                    e.renderer.render(e.scene, e.camera);
                    frame = requestAnimationFrame(tick);
                });
                return () => cancelAnimationFrame(frame);
            }, [ready, paused]);
        "##</script>
    </section>
}
```

The wrapper has a defined size, the canvas fills it through classes, and the
renderer sets only the drawing buffer. Pausing restarts the frame loop and
never the scene. Dispose of textures, controls and every other resource the
scene owns in the first effect's cleanup.

## Native Pickers and Controls

The calendar of `<input type="date">`, the list of a `<select>`, the colour
and file choosers, and the suggestions of a `<datalist>` are drawn, opened
and closed by the browser. PulsePoint never opens or closes one, has no API
for them, and its re-renders write only the attributes and text a binding
names. How a picker behaves — what a second click on a date input does,
whether it reopens on focus, where it is placed — is the browser's, and
differs between browsers.

What a script can do with one:

- **Read what was chosen** with `onchange={…}`: a date, colour or file input
  fires `change` when the choice is committed, and `input` while it is being
  edited. `event.currentTarget.value` is the value; a date is `YYYY-MM-DD`
  whatever the picker shows.
- **Set it** by binding `value={day}` to state, and bound it with
  `min={…}` and `max={…}`.
- **Open it** from a handler with `event.currentTarget.showPicker()`, or
  `inputRef.current.showPicker()` on a `pp-ref`. The browser allows this
  only while it is handling a user's gesture, so it goes in an `on…`
  handler and never in an effect.
- **Close it** by moving focus: `event.currentTarget.blur()`.

```rust
<input type="date" value={day} max={today} onchange={setDay(event.currentTarget.value)} />
<button type="button" onclick={dayInput.current?.showPicker()}>"Choose a day"</button>
```

### Changing When a Picker Opens or Closes

The browser reports whether a picker is open through the `:open`
pseudo-class: `input.matches(":open")` is true while the calendar of a date
input, the list of a `<select>`, or a colour or file chooser is showing. Read
it when it is needed. Never keep a flag of your own for "the picker is open":
it goes out of step the first time the user presses Escape or clicks
outside, and the browser sends no event for either.

One rule shapes every change to a picker: **the browser closes an open
picker when a pointer is pressed, before the page hears about the press.**
By `pointerdown` the picker is already closed and `:open` is false, and the
`click` that follows opens it again. That is why a second click on the
calendar icon of a date input reopens the calendar.

A date input whose second click closes the calendar reads `:open` while the
pointer moves with no button down, which is before any press, and refuses
the click that would open the calendar again:

```rust
#[component]
pub fn DayInput() -> Html {
    html! {
        <section class="day-input">
            <input
                class="day"
                type="date"
                value={day}
                onpointermove={hovered(event)}
                onclick={pressed(event)}
                onchange={setDay(event.currentTarget.value)}
            />
            <script>r##"
                const [day, setDay] = pp.state("");
                const wasOpen = pp.ref(false);
                /** @param {PointerEvent & { currentTarget: HTMLInputElement }} event */
                function hovered(event) {
                    if (event.buttons === 0) {
                        wasOpen.current = event.currentTarget.matches(":open");
                    }
                }
                /** @param {MouseEvent} event */
                function pressed(event) {
                    if (!wasOpen.current) return;
                    event.preventDefault();
                    wasOpen.current = false;
                }
            "##</script>
        </section>
    }
}
```

- `wasOpen` is a `pp.ref`: it is read by the next handler and rendered
  nowhere, so it is not state.
- `event.preventDefault()` on the `click` is what stops the calendar
  opening; the same call on `pointerdown` does not.
- A touch has no pointer movement before its press, so a tap on the icon
  opens the calendar every time. Touch browsers show a date picker as a
  dialog with its own close control.
- `:open` needs a current browser. Where `matches(":open")` throws, write
  the handler so the input keeps the browser's own behaviour.

The other changes use the same two tools: open with `showPicker()` from a
handler, and stop an opening by refusing the `click`. A picker the
application has to control completely — its position, what it lists, how it
closes on every device — is one it draws itself, as a `#[component]`.

When a picker opens or closes where it should not, write the same `<input>`
into a page with no script: if it behaves the same there, the behaviour is
the browser's and no binding will change it.

### Testing a Picker

A browser test reads a picker's state from the browser, so the behaviour
above is held by a test and not by a person clicking. `rahti::browser`
clicks are trusted input, which is what opens a native picker; an untrusted
`element.click()` from a script does not. The calendar icon sits at the
right-hand end of a date input:

```rust
#[tokio::test(flavor = "multi_thread")]
async fn a_second_click_closes_the_calendar() {
    let Some(mut browser) = open("/booking").await else {
        return;
    };
    let (x, y): (f64, f64) = browser
        .eval(
            "(() => { const box = document.querySelector('.day').getBoundingClientRect(); \
             return [box.right - 14, box.top + box.height / 2]; })()",
        )
        .await
        .unwrap();

    assert!(!browser.is_open(".day").await.unwrap());
    for open in [true, false, true] {
        browser.click_at(x, y, 1).await.unwrap();
        browser
            .wait_for(&format!(
                "document.querySelector('.day').matches(':open') === {open}"
            ))
            .await
            .unwrap();
    }
    browser.press("Escape").await.unwrap();
    browser
        .wait_for("!document.querySelector('.day').matches(':open')")
        .await
        .unwrap();
    assert!(browser.errors().is_empty(), "{:?}", browser.errors());
}
```

`is_open(selector)` answers once, `wait_for` waits for the state to settle
after a click, and `show_picker(selector)` opens a picker without finding
its icon. A browser an agent drives through an editor or a preview pane may
not show native pickers at all; this test is where their behaviour is
proved.

`cargo rahti check` says when this is missing. A template that calls
`showPicker()` or reads `matches(":open")`, in a project where no test reads
a picker's state, gets a `note[picker-untested]` at that line under the
`tests` step. It fails nothing: it says that the passing tests did not cover
that behaviour.

## Verifying an Integration

A browser test (`rahti::browser`, see "Browser Tests" in `testing.md`) proves
the ownership contract where a person would notice it breaking:

- change visible state after the integration starts, then check the canvas
  size, the library's attributes and the host's children survived;
- check template-owned `hidden` and `disabled` attributes still update;
- pause and resume read current state without recreating the engine;
- navigate away and back: the old frame loop stops, resources are released,
  and the new mount initializes once;
- end with `browser.errors()` empty.

## Rules

- Browser objects — GPU devices and buffers, contexts, workers, audio
  contexts, media streams, peer connections, observers, database handles —
  live in `pp.ref`, never in `pp.state`.
- Acquire in an effect with `[]` dependencies and release in its cleanup:
  `device.destroy()`, `worker.terminate()`, `audioContext.close()`,
  `track.stop()`, `peerConnection.close()`, `observer.disconnect()`,
  `db.close()`. SPA navigation unmounts the component, so a missing cleanup
  leaks a GPU device or a running worker into the next page.
- Cleanups are synchronous. Start async setup (`requestAdapter()`,
  `getUserMedia()`, `WebAssembly.instantiateStreaming()`) inside the effect
  and guard it with a `cancelled` flag, as above.
- Feed the API from a second effect whose dependencies are the state it reads.
  That effect is the bridge from server data to the GPU, worker, or audio
  graph.
- A function handed to a library, a frame loop, an observer or a socket is a
  plain function, handed over in a `pp.effect` whose dependencies are what
  it reads and taken back in the cleanup. PulsePoint has no hook that wraps
  a function; a callback prop is already one stable function.
- A library mounts into an empty `<div pp-ref={host}></div>`, and a widget
  component's commands are methods it offers with `pp.imperativeHandle`.
- Another library's custom element is written as HTML under its own
  prefix: `{…}` values reach its properties, and its events are `on…`
  handlers, hyphens included: `onrating-change={…}`.
- Per-frame values live in refs and per-frame work runs on
  `requestAnimationFrame`. Never call a state setter every frame; set state
  only when something on screen changes.
- Feature-detect (`if (!navigator.gpu)`) and keep a fallback. WebGPU and most
  device APIs need a secure context: HTTPS, or `localhost` in development.
- APIs that need a user gesture — the hardware `request*()` pickers,
  clipboard writes, fullscreen, the first `AudioContext.resume()` — run inside
  the `on…` handler that received it, not in an effect.
- A component script has no static `import`/`export` and no top-level
  `await`. Load a library with `import()` inside an effect, or with its own
  `<script type="module">` in a root layout.
- Worker scripts, `.wasm` modules, shaders, and model files go in `public/`,
  which serves them at the URL root. A worker is constructed from a
  `TrustedScriptURL` (see "Workers").
- Rahti's default CSP admits this: `worker-src 'self' blob:`, `script-src
  'self'` (an application that compiles WebAssembly adds `'wasm-unsafe-eval'`), and
  `connect-src` with `https:` and `blob:`. A worker script, a library loaded
  with `import()`, and a `.wasm` module must be same-origin (or a `blob:` URL
  for a worker): vendor them into `public/`. An application that narrows its policy must keep these
  sources for the APIs it uses; see `security-middleware.md`.
- The policy also requires Trusted Types with PulsePoint's policy as the only
  one, so a library that writes markup by assigning a string to `innerHTML`
  (or parses one with `DOMParser`) throws. Prefer a library that builds DOM
  nodes or draws to a canvas; one that creates its own Trusted Types policy
  works once its policy name is added to the CSP `trusted-types` directive.
  Never evaluate strings as code — `eval`, `new Function`, string timers —
  the policy refuses all of them.
- Results that must stay authoritative or secret — prices, permissions,
  anything persisted — are computed in Rust behind `#[rpc]`. The browser API
  is for rendering, interaction, and client-side acceleration.

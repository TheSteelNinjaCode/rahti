// Rahti's dev client. Injected into every page, and served, only while dev
// mode is on — a release build never sees this file.
(() => {
  const logUrl = "/__rahti/dev/log";
  const queue = [];
  let flushTimer = null;

  const limit = (value, max = 12000) => {
    const text = String(value);
    return text.length <= max
      ? text
      : `${text.slice(0, max)}…[truncated]`;
  };

  const describe = (value) => {
    if (value instanceof Error) {
      return limit(`${value.name}: ${value.message}\n${value.stack || ""}`);
    }
    if (typeof value === "string") return limit(value);
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "function") return `[Function ${value.name || "anonymous"}]`;
    if (value === undefined) return "undefined";

    const seen = new WeakSet();
    try {
      return limit(JSON.stringify(value, (_key, child) => {
        if (typeof child === "bigint") return `${child}n`;
        if (child instanceof Error) {
          return {
            name: child.name,
            message: child.message,
            stack: child.stack,
          };
        }
        if (child && typeof child === "object") {
          if (seen.has(child)) return "[Circular]";
          seen.add(child);
        }
        return child;
      }));
    } catch {
      return limit(Object.prototype.toString.call(value));
    }
  };

  // The component that holds the focused element, by its tag: where the
  // user was, which is not where a failure is. Nothing outside every
  // component.
  const focused = () => {
    for (let node = document.activeElement; node; node = node.parentElement) {
      const tag = node.localName;
      if (tag.startsWith("x-")) return { focused: `<${tag}>` };
    }
    return {};
  };

  // The runtime's own account of a failure. The last value it hands to the
  // console, or the error it throws, may carry `expression`, the exact
  // source of the binding or handler that failed, `component`, the boundary
  // it failed in, and `block`, that boundary's id as the server wrote it
  // when the page gave it another; the server resolves these to the Rust
  // line the code was written on. A value before the last is what failed,
  // and may be anything.
  const reported = (values) => {
    const found = {};
    for (let index = values.length - 1; index >= 0; index -= 1) {
      const value = values[index];
      if (!value || typeof value !== "object") continue;
      if (typeof value.expression === "string" && !found.expression) {
        found.expression = limit(value.expression);
      }
      if (typeof value.component === "string" && !found.component) {
        found.component = limit(value.component);
        if (typeof value.block === "string") {
          found.block = limit(value.block);
        }
      }
    }
    return found;
  };

  const flush = () => {
    flushTimer = null;
    if (queue.length === 0) return;
    const batch = queue.splice(0, 50);
    const body = JSON.stringify(batch);

    // Browsers cap `keepalive` fetch bodies at 64 KiB and reject larger ones
    // silently; only set `keepalive` when the serialized batch fits safely.
    fetch(logUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
      keepalive: body.length < 60000,
      credentials: "same-origin",
    }).catch(() => {});
  };

  const enqueue = (entry) => {
    queue.push({
      timestamp: new Date().toISOString(),
      url: location.href,
      ...focused(),
      ...entry,
    });
    if (queue.length >= 50) {
      flush();
    } else if (flushTimer === null) {
      flushTimer = setTimeout(flush, 25);
    }
  };

  // A call typed into the browser's console is the developer's, not the
  // page's: every frame under this wrapper is the console's own, which has
  // no address (`<anonymous>:1:9`, `debugger eval code:1:9`), and a
  // built-in it called through, `Array.forEach (<anonymous>)` or an
  // awaited call, has none either.
  const typedByHand = (trace) => {
    const frames = trace.split("\n").slice(1).map((frame) => frame.trim());
    const under = frames.filter((frame) => frame && !frame.includes("/__rahti/dev.js"));
    return under.length > 0 && under.every(
      (frame) => /^at (?:async )?(?:\S+ \()?<anonymous>(?::\d+:\d+)?\)?$/.test(frame)
        || frame.includes("debugger eval code"),
    );
  };

  for (const level of ["warn", "error"]) {
    const original = console[level].bind(console);
    console[level] = (...args) => {
      original(...args);
      const trace = new Error(`console.${level}`).stack || "";
      if (typedByHand(trace)) return;
      enqueue({
        level,
        message: args.map(describe).join(" "),
        stack: trace,
        ...reported(args),
      });
    };
  }

  // The browser's own notice that a ResizeObserver delivered its changes on
  // the next frame: the spec's ordinary behaviour, raised as an error event
  // with no error, and nothing the page did wrong.
  const resizeObserverNotice = (message) =>
    /^ResizeObserver loop (completed with undelivered notifications|limit exceeded)/.test(
      message || "",
    );

  addEventListener("error", (event) => {
    if (event instanceof ErrorEvent && !event.error && resizeObserverNotice(event.message)) {
      return;
    }
    if (!(event instanceof ErrorEvent)) {
      const target = event.target;
      enqueue({
        level: "resource-error",
        message: `Failed to load ${target?.tagName?.toLowerCase?.() || "resource"}`,
        source: target?.src || target?.href || "",
      });
      return;
    }
    enqueue({
      level: "uncaught",
      message: event.message || describe(event.error),
      stack: event.error?.stack || "",
      source: event.filename || "",
      line: event.lineno || 0,
      column: event.colno || 0,
      ...reported([event.error]),
    });
  }, true);

  addEventListener("unhandledrejection", (event) => {
    enqueue({
      level: "unhandledrejection",
      message: describe(event.reason),
      stack: event.reason?.stack || "",
      ...reported([event.reason]),
    });
  });

  addEventListener("pagehide", () => left());
  addEventListener("pagehide", flush);

  // Proof a page really loaded under this server. A route nobody opened has
  // no errors because nothing ran, and only this tells the two cases apart.
  //
  // A load says whether the page was visible, and a `frame` entry follows
  // once an animation frame has run. A hidden page — a background tab, a
  // pane that is not shown — gets no frames, so nothing scheduled on one
  // runs there, and a test of that page proves less than it looks like. The
  // frame is asked for once per load: it arrives late when the page is shown
  // later, and never when it is not. A frame answers for every route loaded
  // since the one before it, each under its own address: a route the page
  // left before its frame ran was shown too.
  //
  // A page left before that frame says so, as `left`: nothing was painted,
  // and the cause is the leaving, not a page that was hidden.
  //
  // `afterMs` is how long after its load the page was left: a page on
  // screen paints well inside a second, so one left later was not shown.
  const awaitingFrame = [];
  const left = () => {
    const now = performance.now();
    for (const { url, at } of awaitingFrame.splice(0)) {
      enqueue({
        level: "left",
        message: "page left before an animation frame ran",
        url,
        afterMs: Math.round(now - at),
      });
    }
  };
  // An element whose box closed over its own content: a pane or section a
  // few pixels tall that hides a screenful. Nothing throws and the page
  // paints, so only measuring the layout finds it. The usual cause is a flex
  // column: a child that hides its overflow has no minimum height there, and
  // is shrunk to nothing when the column runs out of room.
  //
  // An element the page closes itself is not one: a disclosure says so with
  // an attribute, or with a height, maximum height or grid row of zero. The
  // size an author asked for is read from `computedStyleMap`, which tells
  // `auto` from a zero; a browser without it reports nothing.
  const nothing = (style, property) => {
    const size = style.get(property);
    return size instanceof CSSUnitValue && size.value <= 4
      && (size.unit === "px" || size.unit === "percent");
  };
  const closedByThePage = (node) => {
    if (node.matches("[hidden], [inert], [aria-hidden=true], [data-state=closed]")) return true;
    const style = node.computedStyleMap();
    return nothing(style, "height") || nothing(style, "max-height")
      || (nothing(style, "flex-basis") && String(style.get("flex-grow")) === "0")
      || /(^|[\s(,])0(fr|px)/.test(String(style.get("grid-template-rows")));
  };
  // An element as the source writes it: its tag, id and classes.
  const named = (node) => {
    const id = node.id ? `#${node.id}` : "";
    const classes = [...node.classList].map((name) => `.${name}`).join("");
    return limit(`${node.localName}${id}${classes}`, 300);
  };
  const collapsed = () => {
    const found = new Map();
    const boxes = [];
    if (!Element.prototype.computedStyleMap || !Element.prototype.checkVisibility) return found;
    for (const node of document.body?.querySelectorAll("*") ?? []) {
      const { clientHeight: height, scrollHeight: contentHeight } = node;
      if (height > 4 || contentHeight < 40 || node.clientWidth < 40) continue;
      const style = getComputedStyle(node);
      if (style.overflowY === "visible" || /absolute|fixed/.test(style.position)) continue;
      if (!node.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      if (boxes.some((box) => box.contains(node))) continue;
      let closed = false;
      for (let at = node; at && !closed; at = at.parentElement) closed = closedByThePage(at);
      if (closed) continue;
      boxes.push(node);
      const element = named(node);
      const known = found.get(element);
      if (known) {
        known.count += 1;
        continue;
      }
      const parent = getComputedStyle(node.parentElement);
      const shrunk = parent.display.endsWith("flex") && parent.flexDirection.startsWith("column")
        && style.flexShrink !== "0";
      found.set(element, { height, contentHeight, count: 1, cause: shrunk ? "flex-shrink" : "" });
    }
    return found;
  };
  // A component's or a route's tag that took the place of what it holds. The
  // tag is an element with a box, so as a child of a flex or grid container
  // it is the item, and the component's root is a block inside it: the
  // root's `flex-grow` or `grid-column` does nothing, and a tag taller than
  // its container leaves the pane inside it nothing to scroll. Each is
  // reported only where it shows: room left over, a placement not taken, a
  // scroller that grew past the container.
  const TAG = /^(x-|pulse-route-)/;
  const NO_BOX = new Set(["script", "style", "template"]);
  const lays = (style, kind) => style.display.endsWith(kind);
  // What a tag holds, seen through the tags directly inside it.
  const rootsOf = (tag) => [...tag.children].flatMap((child) =>
    NO_BOX.has(child.localName) ? [] : TAG.test(child.localName) ? rootsOf(child) : [child]);
  const px = (value) => Number.parseFloat(value) || 0;
  const roomLeft = (container, style) => {
    const row = style.flexDirection.startsWith("row");
    const items = [...container.children].filter((item) => {
      const own = getComputedStyle(item);
      return own.display !== "none" && !/absolute|fixed/.test(own.position);
    });
    let left = row
      ? container.clientWidth - px(style.paddingLeft) - px(style.paddingRight)
      : container.clientHeight - px(style.paddingTop) - px(style.paddingBottom);
    left -= px(row ? style.columnGap : style.rowGap) * Math.max(0, items.length - 1);
    for (const item of items) {
      const own = getComputedStyle(item);
      left -= row
        ? item.offsetWidth + px(own.marginLeft) + px(own.marginRight)
        : item.offsetHeight + px(own.marginTop) + px(own.marginBottom);
    }
    return left;
  };
  const boxedBy = (tag, container, style) => {
    for (const root of rootsOf(tag)) {
      const own = getComputedStyle(root);
      const around = getComputedStyle(root.parentElement);
      if (/absolute|fixed/.test(own.position) || lays(around, "flex") || lays(around, "grid")) continue;
      const property = lays(style, "grid")
        ? ["grid-column", "grid-row"].find((name) => !/^auto( \/ auto)?$/.test(own.getPropertyValue(name)))
        : own.flexGrow !== "0" && style.flexWrap === "nowrap" && roomLeft(container, style) > 40
          ? "flex-grow" : undefined;
      if (property) return { cause: "property", property, element: named(root) };
    }
    const room = container.clientHeight;
    // A container that scrolls holds content as tall as it likes.
    if (room < 40 || /auto|scroll/.test(style.overflowY)) return null;
    if (Math.max(tag.offsetHeight, tag.scrollHeight) <= room + 40) return null;
    for (const node of tag.querySelectorAll("*")) {
      if (node.clientHeight <= room + 40 || node.scrollHeight > node.clientHeight + 1) continue;
      if (/auto|scroll/.test(getComputedStyle(node).overflowY)) {
        return { cause: "grew", element: named(node), height: node.clientHeight, containerHeight: room };
      }
    }
    return null;
  };
  const boxed = () => {
    const found = new Map();
    for (const tag of document.body?.querySelectorAll("*") ?? []) {
      if (!TAG.test(tag.localName) || !tag.parentElement) continue;
      let container = tag.parentElement;
      let style = getComputedStyle(container);
      while (style.display === "contents" && container.parentElement) {
        container = container.parentElement;
        style = getComputedStyle(container);
      }
      if (!lays(style, "flex") && !lays(style, "grid")) continue;
      if (/contents|none/.test(getComputedStyle(tag).display)) continue;
      const box = boxedBy(tag, container, style);
      if (!box) continue;
      const key = `${tag.localName} ${box.cause} ${box.element}`;
      const known = found.get(key);
      if (known) known.count += 1;
      else found.set(key, { ...box, tag: tag.localName, container: named(container), count: 1 });
    }
    return found.values();
  };
  // Text in almost the colour of what is behind it: the page paints, nothing
  // throws, and nobody can read it. The usual cause is a surface with a fixed
  // colour around text that follows the reader's colour scheme, so it shows
  // in one scheme and not in the other.
  //
  // Only what is certain is reported: text over one opaque colour. An image,
  // a gradient, a filter, or another element between the text and that colour
  // makes the answer a guess, so that text is passed over, as a control that
  // is disabled is.
  const darkScheme = matchMedia("(prefers-color-scheme: dark)");
  let pixel = null;
  // The colours of a stack of layers, from the bottom up, as the screen shows
  // them: any CSS colour, however it is written.
  const mixed = (layers) => {
    pixel ??= new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
    pixel.clearRect(0, 0, 1, 1);
    for (const layer of layers) {
      pixel.fillStyle = layer;
      pixel.fillRect(0, 0, 1, 1);
    }
    return [...pixel.getImageData(0, 0, 1, 1).data];
  };
  const alphas = new Map();
  const alphaOf = (color) => {
    if (!alphas.has(color)) alphas.set(color, mixed([color])[3]);
    return alphas.get(color);
  };
  const luminance = (color) => {
    const [r, g, b] = color.slice(0, 3).map((part) => {
      const value = part / 255;
      return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const hex = (color) =>
    `#${color.slice(0, 3).map((part) => part.toString(16).padStart(2, "0")).join("")}`;
  // The layers under `node`'s text down to the first opaque one, and the
  // element that paints it. `null` when something there is no plain colour.
  const surfaceBehind = (node) => {
    const layers = [];
    for (let at = node; at; at = at.parentElement) {
      const style = getComputedStyle(at);
      if (style.backgroundImage !== "none" || style.filter !== "none"
        || style.mixBlendMode !== "normal") return null;
      for (const drawn of ["::before", "::after"]) {
        const own = getComputedStyle(at, drawn);
        if (!/^(none|normal)$/.test(own.content) && /absolute|fixed/.test(own.position)) return null;
      }
      const alpha = alphaOf(style.backgroundColor);
      if (alpha > 0) layers.unshift(style.backgroundColor);
      if (alpha === 255) return { layers, owner: at };
      // Out of the flow, it stands over something that is not around it.
      if (/absolute|fixed/.test(style.position)) return null;
    }
    // The browser's own canvas, whose colour a page's `color-scheme` changes.
    if (/dark/.test(getComputedStyle(document.documentElement).colorScheme)) return null;
    return { layers: ["#fff", ...layers], owner: null };
  };
  // Whether an element that is not around the text lies across its middle.
  const crossed = (node, owner, box) => {
    const x = box.left + box.width / 2;
    const y = box.top + box.height / 2;
    for (let at = node; at !== owner && at.parentElement; at = at.parentElement) {
      for (const beside of at.parentElement.children) {
        if (beside === at || NO_BOX.has(beside.localName)) continue;
        for (const other of TAG.test(beside.localName) ? rootsOf(beside) : [beside]) {
          const own = other.getBoundingClientRect();
          if (x > own.left && x < own.right && y > own.top && y < own.bottom) return true;
        }
      }
    }
    return false;
  };
  const UNREADABLE = 1.3;
  const unreadable = () => {
    const found = new Map();
    if (!document.body || !Element.prototype.checkVisibility || !window.OffscreenCanvas) return found;
    const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const checked = new Set();
    for (let text = texts.nextNode(); text && checked.size < 3000; text = texts.nextNode()) {
      const node = text.parentElement;
      if (checked.has(node) || !/\S/.test(text.data)) continue;
      if (NO_BOX.has(node.localName) || node.localName === "option") continue;
      checked.add(node);
      const style = getComputedStyle(node);
      if (style.textShadow !== "none" || style.webkitTextFillColor !== style.color) continue;
      if (alphaOf(style.color) === 0) continue;
      const surface = surfaceBehind(node);
      if (!surface) continue;
      const background = mixed(surface.layers);
      const color = mixed([...surface.layers, style.color]);
      const [light, dark] = [luminance(color), luminance(background)].sort((a, b) => b - a);
      const ratio = (light + 0.05) / (dark + 0.05);
      if (ratio >= UNREADABLE) continue;
      if (node.closest(":disabled, [aria-disabled=true], [aria-hidden=true], [inert], svg")) continue;
      if (!node.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      const range = document.createRange();
      range.selectNodeContents(text);
      const box = range.getBoundingClientRect();
      if (box.width < 4 || box.height < 4 || node.clientWidth === 1) continue;
      if (crossed(node, surface.owner, box)) continue;
      const element = named(node);
      const behind = surface.owner ? named(surface.owner) : "";
      const key = `${element} ${behind} ${hex(color)} ${hex(background)}`;
      const known = found.get(key);
      if (known) {
        known.count += 1;
        continue;
      }
      found.set(key, {
        element,
        surface: behind,
        color: hex(color),
        background: hex(background),
        ratio: Math.round(ratio * 100) / 100,
        scheme: darkScheme.matches ? "dark" : "light",
        count: 1,
      });
    }
    return found;
  };
  const measureText = (url) => {
    for (const text of [...unreadable().values()].slice(0, 20)) {
      enqueue({
        level: "unreadable",
        message: `${text.element} is ${text.color} on ${text.background}`,
        url,
        viewport: `${innerWidth}x${innerHeight}`,
        ...text,
      });
    }
  };
  // The other scheme is another page to read, and `cargo rahti status
  // --visit` shows each page in both.
  darkScheme.addEventListener("change", () => setTimeout(() => measureText(location.href), 300));
  // Measured a moment after the frame, so what the page's scripts render at
  // once is in it, and only while the route it was painted for is shown.
  const measure = (path, url) => {
    if (location.pathname !== path) return;
    for (const [element, box] of [...collapsed()].slice(0, 20)) {
      enqueue({
        level: "collapsed",
        message: `${element} is ${box.height}px tall over ${box.contentHeight}px of content`,
        url,
        element,
        viewport: `${innerWidth}x${innerHeight}`,
        ...box,
      });
    }
    for (const box of [...boxed()].slice(0, 20)) {
      enqueue({
        level: "component-box",
        message: `<${box.tag}> is the item of ${box.container}, not ${box.element}`,
        url,
        viewport: `${innerWidth}x${innerHeight}`,
        ...box,
      });
    }
    measureText(url);
  };
  const loaded = (message) => {
    enqueue({ level: "load", message, visibility: document.visibilityState });
    awaitingFrame.push({ url: location.href, at: performance.now() });
    if (awaitingFrame.length > 1) return;
    requestAnimationFrame(() => {
      for (const { url } of awaitingFrame.splice(0)) {
        enqueue({ level: "frame", message: "animation frame ran", url });
      }
      setTimeout(measure, 300, location.pathname, location.href);
    });
  };
  loaded("page loaded");

  // A client navigation opens a route too, without a page load: record each
  // new path the history moves to, whether the runtime pushed it or Back and
  // Forward returned to it. A state change that keeps the path — scroll
  // positions, a query the page rewrites — is not a new route.
  let shownPath = location.pathname;
  const navigated = () => {
    if (location.pathname === shownPath) return;
    shownPath = location.pathname;
    loaded("page navigated");
  };
  for (const method of ["pushState", "replaceState"]) {
    const original = history[method].bind(history);
    history[method] = (...args) => {
      const result = original(...args);
      navigated();
      return result;
    };
  }
  addEventListener("popstate", navigated);

  // A simulated native bridge, so a package's screens are built and checked
  // in a browser at the package's size instead of on an emulator.
  //
  // `?rahti-native=android` or `?rahti-native=windows` turns it on for this
  // tab, and it stays on across reloads and navigation until
  // `?rahti-native=off`. It publishes `window.rahtiNative` with that platform
  // and that platform's allowlist, so `has(...)` answers as the package would
  // and anything that reads `platform` (a bottom bar, an icon rail) renders.
  // Each `invoke` is written to `.rahti/dev.log` as a `native` entry with its
  // payload, then does what the page's web fallback would. It proves the
  // page's half of a native call; what the operating system does with it —
  // the dialog, the notification, the Back button, the status bar, push —
  // is seen on a device.
  //
  // This script runs before the deferred module scripts, so the bridge
  // exists before any component reads it. A real bridge, which a package
  // under `cargo rahti native dev` already has, is never replaced.
  (() => {
    const key = "rahti-native";
    let platform = new URLSearchParams(location.search).get(key);
    try {
      if (platform === null) platform = sessionStorage.getItem(key);
      else if (platform === "off" || platform === "") sessionStorage.removeItem(key);
      else sessionStorage.setItem(key, platform);
    } catch {
      // No storage (a private window, blocked site data): the query alone.
    }
    // A native route tree under `/_native/<target>` activates that target's
    // simulated bridge automatically in dev mode without persisting into
    // `sessionStorage`, so navigating back to `/` stays a plain browser tab.
    if (platform === null) {
      const path = location.pathname;
      if (path === "/_native/android" || path.startsWith("/_native/android/")) {
        platform = "android";
      } else if (path === "/_native/desktop" || path.startsWith("/_native/desktop/")) {
        platform = "windows";
      }
    }
    if (!platform || platform === "off") return;
    if (window.rahtiNative) return;
    if (platform !== "android" && platform !== "windows") {
      console.warn(`?${key}=${platform}: the simulated bridge is android or windows.`);
      try {
        sessionStorage.removeItem(key);
      } catch {}
      return;
    }

    const commands = [/* rahti:native-commands */];
    const offered = commands.filter((command) => !command.only || command.only === platform);
    const report = (message) => {
      enqueue({ level: "native", message });
      console.info(`[rahtiNative, simulated ${platform}] ${message}`);
    };
    const text = (value) => (value === undefined || value === null ? "" : String(value));
    const external = (value) => {
      try {
        const url = new URL(text(value).trim());
        if (url.protocol === "mailto:") return true;
        return (url.protocol === "http:" || url.protocol === "https:") && url.host !== "";
      } catch {
        return false;
      }
    };
    const permission = async (request) => {
      if (typeof Notification === "undefined") return "denied";
      let state = Notification.permission;
      if (state === "default" && request) state = await Notification.requestPermission();
      return state === "default" ? "prompt" : state;
    };

    // What each command does here: the web fallback the documentation names.
    const run = {
      platform: () => platform,
      app_version: () => "simulated",
      app_data_dir: () => "(simulated: a package keeps its data in the platform's application-data directory)",
      open_external: ({ url }) => {
        if (!external(url)) throw new Error("rahtiNative: only http, https and mailto URLs are opened.");
        window.open(text(url).trim(), "_blank", "noopener");
      },
      choose_file: ({ extensions }) => new Promise((resolve) => {
        const input = document.createElement("input");
        input.type = "file";
        if (Array.isArray(extensions)) input.accept = extensions.map((e) => `.${e}`).join(",");
        input.addEventListener("change", () => resolve(input.files?.[0]?.name ?? null));
        input.addEventListener("cancel", () => resolve(null));
        input.click();
      }),
      alert: ({ message }) => {
        window.alert(text(message));
      },
      confirm: ({ message }) => window.confirm(text(message)),
      notification_permission: ({ request }) => permission(Boolean(request)),
      notify: async ({ title, body }) => {
        if ((await permission(true)) !== "granted") return false;
        new Notification(text(title), { body: text(body) });
        return true;
      },
      haptic: () => {
        navigator.vibrate?.(10);
      },
      toast: ({ message }) => {
        if (typeof window.toast?.add === "function") window.toast.add({ title: text(message) });
      },
      share: async ({ text: words, url, title }) => {
        if (!text(words).trim() && !text(url).trim()) {
          throw new Error("rahtiNative: share needs text or a url.");
        }
        if (text(url).trim() && !external(url)) {
          throw new Error("rahtiNative: only http, https and mailto URLs are shared.");
        }
        if (typeof navigator.share === "function") {
          await navigator.share({ text: words, url, title }).catch(() => {});
        }
      },
    };

    const api = Object.freeze({
      available: true,
      platform,
      version: "simulated",
      has: (capability) => offered.some((command) => command.capability === capability),
      invoke: (name, payload) => {
        if (!offered.some((command) => command.name === name)) {
          return Promise.reject(
            new Error(`rahtiNative: \`${name}\` is not a native command this application exposes.`),
          );
        }
        report(`invoke ${name} ${describe(payload ?? {})}`);
        const command = run[name];
        if (!command) {
          return Promise.reject(
            new Error(`rahtiNative: \`${name}\` has no browser stand-in; check it on a device.`),
          );
        }
        return Promise.resolve().then(() => command(payload || {}));
      },
    });

    window.rahtiNative = api;
    report(`simulated ${platform} bridge on: ${offered.map((c) => c.capability).join(", ")}`);
  })();

  let boot = null;

  const answered = (id) => {
    // First answer of the session: remember which server gave it.
    if (boot === null) {
      boot = id;
      return;
    }
    // The id moved, so the process was rebuilt and restarted underneath us
    // and this page is stale. This is what makes a `page.rs` edit reach the
    // browser: the server does not have to survive the restart, only be
    // recognisably different after it.
    if (boot !== id) location.reload();
  };

  // The stream ended: the server is being replaced. A browser retries a
  // refused connection slowly, and each attempt can take seconds to fail, so
  // the next server is asked for several times a second, each request on its
  // own. The first one sent after that server listens is answered at once.
  let asking = null;
  const stopAsking = () => {
    clearInterval(asking);
    asking = null;
  };
  const ask = () => {
    fetch("/__rahti/dev/boot", { cache: "no-store" })
      .then((response) => (response.ok ? response.text() : ""))
      .then((id) => {
        if (!id) return;
        stopAsking();
        answered(id);
      })
      .catch(() => {});
  };
  const lost = () => {
    if (asking === null && boot !== null) asking = setInterval(ask, 200);
  };

  // What the build of the next server is doing, over the page it will
  // replace: a badge while it runs, the compiler's errors when it fails.
  // The panel hangs off the root element, so a navigation that replaces the
  // body leaves it, and everything in it is written as text.
  let panel = null;
  const element = (tag, style, text) => {
    const made = document.createElement(tag);
    Object.assign(made.style, style);
    if (text !== undefined) made.textContent = text;
    return made;
  };
  const showBuild = (state, message) => {
    panel?.remove();
    panel = null;
    const type = { fontFamily: "ui-monospace, Consolas, monospace", fontSize: "13px" };
    if (state === "building" || state === "checking") {
      panel = element("div", {
        ...type,
        position: "fixed",
        right: "12px",
        bottom: "12px",
        zIndex: "2147483647",
        padding: "6px 10px",
        borderRadius: "6px",
        background: "#111827",
        color: "#f9fafb",
        boxShadow: "0 2px 8px rgba(0, 0, 0, 0.3)",
      }, state === "building" ? "Rebuilding…" : "Checking…");
      panel.setAttribute("role", "status");
    } else if (state === "failed") {
      panel = element("div", {
        ...type,
        position: "fixed",
        inset: "0",
        zIndex: "2147483647",
        overflow: "auto",
        padding: "24px",
        background: "rgba(17, 24, 39, 0.96)",
        color: "#f9fafb",
        lineHeight: "1.5",
      });
      panel.setAttribute("role", "alert");
      const dismiss = element("button", {
        ...type,
        float: "right",
        padding: "4px 10px",
        border: "1px solid #6b7280",
        borderRadius: "6px",
        background: "transparent",
        color: "inherit",
        cursor: "pointer",
      }, "Dismiss");
      dismiss.type = "button";
      dismiss.addEventListener("click", () => showBuild("ok", ""));
      panel.append(
        dismiss,
        element("div", { fontSize: "16px", fontWeight: "700", color: "#fca5a5" }, "Build failed"),
        element(
          "div",
          { margin: "4px 0 16px", color: "#d1d5db" },
          "The source does not compile. Fix the error and save.",
        ),
        element("pre", { ...type, margin: "0", whiteSpace: "pre-wrap" }, message),
      );
    } else {
      return;
    }
    panel.id = "rahti-dev-build";
    document.documentElement.append(panel);
  };

  // Dev-only browser session handoff UI. Shown in the developer's own browser
  // tabs so they can approve or revoke temporary local access without pasting
  // credentials; suppressed inside `cargo rahti status --visit` screenshots.
  let sessionPanel = null;
  const showSession = (report) => {
    sessionPanel?.remove();
    sessionPanel = null;
    if (window.__rahtiDevVisit) return;
    if (!report || (report.state !== "pending" && report.state !== "active")) return;

    const type = { fontFamily: "ui-monospace, Consolas, monospace", fontSize: "13px" };
    if (report.state === "pending") {
      const paths = Array.isArray(report.paths) && report.paths.length > 0
        ? report.paths.join(", ")
        : "protected routes";
      const box = element("div", {
        ...type,
        position: "fixed",
        right: "16px",
        bottom: "16px",
        zIndex: "2147483647",
        maxWidth: "360px",
        padding: "14px 16px",
        borderRadius: "8px",
        background: "#111827",
        color: "#f9fafb",
        boxShadow: "0 10px 25px rgba(0, 0, 0, 0.35)",
        border: "1px solid #374151",
        lineHeight: "1.45",
      });
      box.setAttribute("role", "dialog");
      box.setAttribute("aria-label", "Rahti dev session request");

      const statusLine = element("div", { marginTop: "8px", color: "#fca5a5", display: "none" }, "");
      const actions = element("div", { display: "flex", gap: "8px", marginTop: "12px" });
      const approveBtn = element("button", {
        ...type,
        padding: "6px 12px",
        borderRadius: "6px",
        border: "0",
        background: "#2563eb",
        color: "#ffffff",
        fontWeight: "600",
        cursor: "pointer",
      }, "Share session");
      approveBtn.type = "button";
      const denyBtn = element("button", {
        ...type,
        padding: "6px 12px",
        borderRadius: "6px",
        border: "1px solid #4b5563",
        background: "transparent",
        color: "#e5e7eb",
        cursor: "pointer",
      }, "Deny");
      denyBtn.type = "button";

      const sendDecision = async (decision) => {
        approveBtn.disabled = true;
        denyBtn.disabled = true;
        statusLine.style.display = "none";
        try {
          const res = await fetch("/__rahti/dev/session/respond", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            credentials: "same-origin",
            body: JSON.stringify({ id: String(report.id || ""), decision }),
          });
          if (!res.ok) {
            const payload = await res.json().catch(() => null);
            statusLine.textContent = payload?.error || `Request failed (${res.status}).`;
            statusLine.style.display = "block";
            approveBtn.disabled = false;
            denyBtn.disabled = false;
          }
        } catch {
          statusLine.textContent = "Could not reach the dev server.";
          statusLine.style.display = "block";
          approveBtn.disabled = false;
          denyBtn.disabled = false;
        }
      };
      approveBtn.addEventListener("click", () => sendDecision("approve"));
      denyBtn.addEventListener("click", () => sendDecision("deny"));
      actions.append(approveBtn, denyBtn);

      box.append(
        element("div", { fontWeight: "700", marginBottom: "4px" }, "Agent requested session access"),
        element("div", { color: "#d1d5db" }, `Paths: ${paths}`),
        element("div", { color: "#93c5fd", marginTop: "2px" }, `Code: ${String(report.code || "")}`),
        element(
          "div",
          { color: "#9ca3af", fontSize: "12px", marginTop: "6px" },
          "Shares your local dev session in server memory for 15 min. No credentials are logged or shown to the agent.",
        ),
        statusLine,
        actions,
      );
      sessionPanel = box;
    } else if (report.state === "active") {
      const pill = element("div", {
        ...type,
        position: "fixed",
        right: "12px",
        bottom: "12px",
        zIndex: "2147483646",
        display: "flex",
        alignItems: "center",
        gap: "10px",
        padding: "6px 10px",
        borderRadius: "6px",
        background: "#111827",
        color: "#f9fafb",
        border: "1px solid #374151",
        boxShadow: "0 2px 8px rgba(0, 0, 0, 0.3)",
      });
      pill.setAttribute("role", "status");
      const revokeBtn = element("button", {
        ...type,
        padding: "2px 8px",
        borderRadius: "4px",
        border: "1px solid #6b7280",
        background: "transparent",
        color: "#fca5a5",
        cursor: "pointer",
      }, "Revoke");
      revokeBtn.type = "button";
      revokeBtn.addEventListener("click", () => {
        fetch("/__rahti/dev/session/revoke", {
          method: "POST",
          credentials: "same-origin",
        }).catch(() => {});
      });
      pill.append(element("span", {}, "Dev session shared"), revokeBtn);
      sessionPanel = pill;
    }
    if (sessionPanel) {
      sessionPanel.id = "rahti-dev-session";
      document.documentElement.append(sessionPanel);
    }
  };

  // What each event of the server's stream does to this page.
  const heard = {
    boot: (id) => {
      stopAsking();
      answered(id);
    },
    lost,
    build: (data) => {
      const report = JSON.parse(data);
      showBuild(String(report.state), String(report.message || ""));
    },
    session: (data) => showSession(JSON.parse(data)),
    reload: () => location.reload(),
    // Stylesheets can be swapped in place. Re-pointing `href` re-fetches the
    // sheet without rebuilding the DOM, so scroll position and any client
    // state survive an edit.
    css: () => {
      for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
        const url = new URL(link.href, location.href);
        url.searchParams.set("rahti-dev", Date.now().toString());
        link.href = url.href;
      }
    },
  };
  const hear = (name, data) => {
    try {
      heard[name]?.(data);
    } catch {
      // An event this client cannot read does nothing.
    }
  };

  // A browser opens six connections to one address, shared by all its tabs,
  // and a stream keeps one for as long as it is open. So one tab holds the
  // stream, whichever has the lock, and tells the others what it hears;
  // when it goes, the browser gives the lock to the next. Where there are no
  // locks, as on an address that is not secure, each tab holds its own.
  const tabs = navigator.locks && typeof BroadcastChannel === "function"
    ? new BroadcastChannel("rahti-dev")
    : null;
  const me = Math.random().toString(36).slice(2);
  // The state a tab opened later has to be told, kept by the one that listens.
  const state = new Map();
  let listening = false;
  const listen = () => {
    listening = true;
    const source = new EventSource("/__rahti/dev");
    const pass = (name, data) => {
      if (name === "boot" || name === "build" || name === "session") state.set(name, data);
      tabs?.postMessage({ name, data });
      hear(name, data);
    };
    for (const name of ["boot", "build", "session", "reload", "css"]) {
      source.addEventListener(name, (event) => pass(name, event.data));
    }
    source.addEventListener("error", () => {
      state.clear();
      pass("lost");
    });
  };
  if (tabs) {
    tabs.addEventListener("message", ({ data: said }) => {
      if (said.name === "opened") {
        if (!listening) return;
        for (const [name, data] of state) tabs.postMessage({ name, data, to: said.from });
      } else if (!said.to || said.to === me) {
        hear(said.name, said.data);
      }
    });
    tabs.postMessage({ name: "opened", from: me });
    // Held until the page goes away.
    navigator.locks.request("rahti-dev", () => {
      listen();
      return new Promise(() => {});
    }).catch(listen);
  } else {
    listen();
  }
})();

// Installed before application code in the CLI's temporary tab only.
(base => {
    if (window !== top || location.origin !== new URL(base).origin) return;
    const events = [];
    const requests = [];
    const origins = new WeakMap();
    const pendingScripts = [];
    const outstanding = new Set();
    let rpcCount = 0, sequence = 0;
    // Start a separate window at each identity read. Drain earlier changes
    // before accepting another candidate, even within the same JS turn.
    const pendingReads = new Map();
    function mutations(records) {
        if (!records.length) return;
        const domMs = now();
        for (const [item, edge] of pendingReads) {
            item.flow = {...edge, domMs, mutation: records[0].type,
                competingRequests: pendingReads.size - 1};
        }
        pendingReads.clear();
        changes.disconnect();
    }
    const changes = new MutationObserver(mutations);
    function link(event, name, value) {
        const rpc = origins.get(value);
        if (rpc === undefined) return;
        const links = event.responseReads ??= [];
        if (links.length < 64 && !links.some(edge => edge.rpc === rpc && edge.name === name))
            links.push({rpc, name});
        const item = requests[rpc - 1];
        if (item.flow) return;
        mutations(changes.takeRecords());
        if (item.flow) return;
        if (!pendingReads.size) {
            changes.observe(document, {subtree:true, childList:true, attributes:true, characterData:true});
            queueMicrotask(() => {
                mutations(changes.takeRecords());
                pendingReads.clear();
                changes.disconnect();
            });
        }
        pendingReads.set(item, {name, sequence:event.sequence, readMs:now()});
    }
    let active, dropped = 0, step = 0, registered = false;
    const now = () => Math.round(performance.now() * 100) / 100;
    function noteRead(event, name, key = "reads") {
        if (!event || typeof name !== "string" || name === "pp" ||
            name.startsWith("__pp_") || event[key].includes(name)) return;
        if (event[key].length < 64) event[key].push(name);
        else dropped++;
    }
    const record = (kind, id, fn) => function (...args) {
        const parent = active;
        active = {kind, id, step, sequence: ++sequence, parent: parent?.sequence, atMs: now(), reads: []};
        if (events.length < 2048) events.push(active);
        else dropped++;
        if (kind === "scripts" && pendingScripts.length) {
            const batch = pendingScripts.splice(0);
            for (const item of batch) {
                outstanding.delete(item);
                item.scriptMs = active.atMs;
                item.script = id;
                item.scriptSequence = active.sequence;
                pendingDom.add(item);
                item.startToScriptMs = +(active.atMs - item.startMs).toFixed(2);
            }
            observer.observe(document, {subtree: true, attributes: true, characterData: true, childList: true});
            requestAnimationFrame(() => {
                const stamp = now();
                for (const item of batch) item.frameCallbackMs = stamp;
            });
        }
        try {
            const result = Reflect.apply(fn, this, args);
            if (kind !== "scripts" || !result || typeof result !== "object") return result;
            // Bare identifiers can be resolved without a registry expression.
            // Attribute accesses to this script invocation, including scope copies.
            const owner = active;
            owner.scopeAccesses = [];
            const names = new Set(Object.keys(result));
            return new Proxy(result, {
                get(target, name, receiver) {
                    const value = Reflect.get(target, name, receiver);
                    if (name !== "pp" && names.has(name)) {
                        noteRead(owner, name, "scopeAccesses");
                        link(owner, name, value);
                        if (active && active !== owner) link(active, name, value);
                    }
                    return value;
                }
            });
        }
        finally { active = parent; }
    };
    globalThis[Symbol.for("rahti.trace")] = {
        table(kind, entries) {
            registered = true;
            const encoder = new TextEncoder();
            for (const [key, fn] of Object.entries(entries)) {
                // Same UTF-8 FNV-1a fingerprint as the manifest. Never emit source.
                let id = 0xcbf29ce484222325n;
                for (const byte of encoder.encode(key))
                    id = BigInt.asUintN(64, (id ^ BigInt(byte)) * 0x100000001b3n);
                entries[key] = record(kind, id.toString(16).padStart(16, "0"), fn);
            }
            return entries;
        },
        read(name) {
            noteRead(active, name);
        },
        snapshot(next) {
            step = next;
            return {document: performance.timeOrigin, registered, events, requests, sockets, dropped, rpcCount, omittedRequests: rpcCount - requests.length};
        }
    };
    // Observe only while a response is awaiting a DOM change. No DOM
    // content, attribute values or node references leave the observer.
    const pendingDom = new Set();
    const observer = new MutationObserver(() => {
        const stamp = now();
        for (const item of pendingDom) {
            item.domMs = stamp;
            item.startToDomMs = +(stamp - item.startMs).toFixed(2);
        }
        pendingDom.clear();
        observer.disconnect();
    });
    // Record only local framework socket names and lifecycle counters.
    const sockets = [];
    window.WebSocket = new Proxy(window.WebSocket, {
        construct(target, args, receiver) {
            const socket = Reflect.construct(target, args, receiver);
            const url = new URL(socket.url);
            const name = url.searchParams.get("name");
            if (url.host === location.host && url.protocol === (location.protocol === "https:" ? "wss:" : "ws:") &&
                url.pathname === "/__pulsepoint/ws" && name && /^[a-zA-Z_][a-zA-Z_0-9]{0,127}$/.test(name)) {
                if (sockets.length >= 128) dropped++;
                else {
                    const item = {name, step, initiator:active?.sequence, startMs:now(), received:0};
                    sockets.push(item);
                    socket.addEventListener("open", () => { item.openMs = now(); });
                    socket.addEventListener("message", () => { item.received++; });
                    socket.addEventListener("error", () => { item.failed = true; });
                    socket.addEventListener("close", event => { item.closeCode = event.code; });
                }
            }
            return socket;
        }
    });
    const fetch = window.fetch;
    window.fetch = function (url, options) {
        const method = options?.headers?.["X-PP-Function"];
        if (!method || !/^[a-zA-Z_][a-zA-Z_0-9]{0,127}$/.test(method) ||
            typeof url !== "string" || new URL(url, location.href).origin !== location.origin)
            return Reflect.apply(fetch, this, arguments);
        rpcCount++;
        if (outstanding.size === 1) outstanding.values().next().value.overlap = true;
        if (requests.length >= 2048) {
            dropped++;
            return Reflect.apply(fetch, this, arguments);
        }
        const item = {rpc: rpcCount, method, step, startMs: now(), overlap: outstanding.size > 0,
            initiator: active?.sequence};
        outstanding.add(item);
        requests.push(item);
        const result = Reflect.apply(fetch, this, [url, {...options, headers: {...options.headers, "X-Rahti-Trace": "1"}}]);
        result.then(response => {
            pendingScripts.push(item);
            item.headersMs = now();
            // Observe only objects the app decodes. Never consume or clone a body.
            if (response.ok && Object.isExtensible(response)) {
                const decode = response.json;
                Object.defineProperty(response, "json", {configurable: true, writable: true,
                    value: function (...args) {
                        return Reflect.apply(decode, this, args).then(value => {
                            item.decodedMs = now();
                            // Bound both visits and queue size for wide or deep JSON.
                            const queue = [value];
                            let budget = 512;
                            for (let i = 0; i < queue.length; i++) {
                                const node = queue[i];
                                if (!node || typeof node !== "object") continue;
                                origins.set(node, item.rpc);
                                for (const key in node) {
                                    if (!Object.hasOwn(node, key)) continue;
                                    if (!budget) { item.identityTruncated = true; break; }
                                    budget--;
                                    if (node[key] && typeof node[key] === "object") queue.push(node[key]);
                                }
                            }
                            return value;
                        });
                    }
                });
            }
            item.status = response.status;
            const traceId = response.headers.get("X-Rahti-Trace");
            if (traceId && /^[0-9a-f]{16}$/.test(traceId)) item.traceId = traceId;
            const id = response.headers.get("X-Request-Id");
            if (id && /^[a-zA-Z0-9_.:-]{1,128}$/.test(id)) item.requestId = id;
        }, () => { item.failed = true; outstanding.delete(item); });
        return result;
    };
})

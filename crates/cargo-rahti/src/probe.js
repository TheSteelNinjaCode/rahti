// A fixed DevTools function. The caller supplies JSON data only.
async ({ base, kind, name, args, frame, clients, count, replies, expect, timeout, trace }) => {
    const local = () => location.origin === new URL(base).origin;
    if (!local()) return { ok: false, reason: "Origin changed" };
    const started = performance.now();
    const elapsed = () => Math.round(performance.now() - started);
    const same = (a, b) => {
        if (a === b) return true;
        if (!a || !b || typeof a !== "object" || typeof b !== "object" ||
            Array.isArray(a) !== Array.isArray(b)) return false;
        return Object.keys(a).length === Object.keys(b).length &&
            Object.keys(a).every(k => Object.hasOwn(b, k) && same(a[k], b[k]));
    };
    let completed = 0, sent = 0, failure;
    const latency = [];
    const statuses = {};
    const sockets = new Set();
    const fail = reason => { failure ??= reason; };
    const check = value => {
        if (expect !== undefined && !same(value, expect)) fail("Unexpected response");
        else completed++;
    };
    const progress = Array.from({length: clients}, (_, client) => ({
        client, sent: 0, received: 0, firstReplyMs: null, lastReplyMs: null
    }));
    function receivedBy(row) {
        row.received++;
        row.lastReplyMs = elapsed();
        row.firstReplyMs ??= row.lastReplyMs;
    }
    async function rpc(row) {
        for (let i = 0; i < count && !failure; i++) {
            const at = performance.now();
            sent++;
            row.sent++;
            try {
                const result = await pp.rpc(name, args);
                receivedBy(row);
                if (result?.cancelled === true) fail("RPC cancelled");
                else check(result);
            } catch (e) {
                const status = Number(e?.status) || 0;
                statuses[status] = (statuses[status] ?? 0) + 1;
                row.status = status;
                fail("RPC failed");
            }
            latency.push(performance.now() - at);
        }
    }
    function socket(row) {
        return new Promise(resolve => {
            const ws = new WebSocket(new URL("/__pulsepoint/ws?name=" + encodeURIComponent(name),
                location.origin.replace(/^http/, "ws")));
            sockets.add(ws);
            let received = 0;
            ws.onopen = () => {
                row.openMs = elapsed();
                ws.send(JSON.stringify(args));
                for (let i = 0; i < count; i++) {
                    ws.send(JSON.stringify(frame));
                    sent++;
                    row.sent++;
                }
            };
            ws.onmessage = event => {
                let data;
                try { data = JSON.parse(event.data); }
                catch { fail("Invalid frame"); ws.close(); return; }
                if (data && typeof data === "object" && Object.keys(data).length === 1) {
                    if (Object.hasOwn(data, "__pp")) return;
                    if (Object.hasOwn(data, "error")) { fail("Socket refused frame"); ws.close(); return; }
                }
                receivedBy(row);
                check(data);
                if (++received >= count * replies || failure) ws.close(1000);
            };
            ws.onerror = () => fail("Socket error");
            ws.onclose = event => {
                row.closeCode = event.code;
                row.clean = event.wasClean;
                if (!event.wasClean || event.code !== 1000) fail("Socket closed abnormally");
                sockets.delete(ws);
                if (received !== count * replies) fail("Unexpected reply count");
                resolve();
            };
        });
    }
    const expected = clients * count * (kind === "rpc" ? 1 : replies);
    let timer;
    try {
        await Promise.race([
            Promise.all(progress.map(kind === "rpc" ? rpc : socket)),
            new Promise(resolve => { timer = setTimeout(() => { fail("Deadline exceeded"); resolve(); }, timeout); })
        ]);
    } catch { fail("Client error"); }
    finally {
        clearTimeout(timer);
        for (const ws of sockets) ws.close();
    }
    latency.sort((a,b) => a-b);
    const percentile = p => latency[Math.ceil(p * latency.length) - 1] ?? null;
    return {ok: !failure && completed === expected, reason: failure, sent, completed, expected,
        elapsedMs:elapsed(), statuses, trace: trace ? progress : undefined, rpcP50Ms:percentile(.5), rpcP99Ms:percentile(.99)};
}

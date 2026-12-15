// One synchronous action per document. Rust owns the deadline.
({base, action: {click, waitPath, selector, text}}) => {
    if (location.origin !== new URL(base).origin) return "Origin changed";
    if (document.readyState === "loading") return "pending";
    if (performance.getEntriesByType("navigation")[0]?.responseStatus >= 400)
        return "Document returned an HTTP error";
    if (waitPath)
        return location.pathname === waitPath && !location.search && !location.hash &&
            document.readyState === "complete" ? "done" : "pending";
    let element;
    try { element = document.querySelector(click ?? selector); }
    catch { return "Invalid selector"; }
    if (!element) return "Element missing";
    if (!click) return element.textContent.includes(text) ? "done" : "Text mismatch";
    if (element.matches(":disabled")) return "Control disabled";
    const link = element.closest("a[href]");
    if (link && (link.origin !== location.origin || (link.target && link.target !== "_self")))
        return "Expected a local link in this tab";
    element.click();
    return "done";
}

// ../../Rust/rahti-framework/rahti-dev/public/js/tailwind-merge.mjs
var e = (e, t) => {
	let n = Array(e.length + t.length);
	for (let t = 0; t < e.length; t++) n[t] = e[t];
	for (let r = 0; r < t.length; r++) n[e.length + r] = t[r];
	return n;
}, t = (e, t) => ({
	classGroupId: e,
	validator: t
}), n = (e = /* @__PURE__ */ new Map(), t = null, n) => ({
	nextPart: e,
	validators: t,
	classGroupId: n
}), r = "-", i = [], a = "arbitrary..", o = (t) => {
	let n = l(t), { conflictingClassGroups: a, conflictingClassGroupModifiers: o } = t;
	return {
		getClassGroupId: (e) => {
			if (e.startsWith("[") && e.endsWith("]")) return c(e);
			let t = e.split(r);
			return s(t, +(t[0] === "" && t.length > 1), n);
		},
		getConflictingClassGroupIds: (t, n) => {
			if (n) {
				let n = o[t], r = a[t];
				return n ? r ? e(r, n) : n : r || i;
			}
			return a[t] || i;
		}
	};
}, s = (e, t, n) => {
	if (e.length - t === 0) return n.classGroupId;
	let i = e[t], a = n.nextPart.get(i);
	if (a) {
		let n = s(e, t + 1, a);
		if (n) return n;
	}
	let o = n.validators;
	if (o === null) return;
	let c = t === 0 ? e.join(r) : e.slice(t).join(r), l = o.length;
	for (let e = 0; e < l; e++) {
		let t = o[e];
		if (t.validator(c)) return t.classGroupId;
	}
}, c = (e) => e.slice(1, -1).indexOf(":") === -1 ? void 0 : (() => {
	let t = e.slice(1, -1), n = t.indexOf(":"), r = t.slice(0, n);
	return r ? a + r : void 0;
})(), l = (e) => {
	let { theme: t, classGroups: n } = e;
	return u(n, t);
}, u = (e, t) => {
	let r = n();
	for (let n in e) {
		let i = e[n];
		d(i, r, n, t);
	}
	return r;
}, d = (e, t, n, r) => {
	let i = e.length;
	for (let a = 0; a < i; a++) {
		let i = e[a];
		ee(i, t, n, r);
	}
}, ee = (e, t, n, r) => {
	typeof e == "string" ? f(e, t, n) : typeof e == "function" ? p(e, t, n, r) : m(e, t, n, r);
}, f = (e, t, n) => {
	let r = e === "" ? t : h(t, e);
	r.classGroupId = n;
}, p = (e, n, r, i) => {
	te(e) ? d(e(i), n, r, i) : (n.validators === null && (n.validators = []), n.validators.push(t(r, e)));
}, m = (e, t, n, r) => {
	let i = Object.entries(e), a = i.length;
	for (let e = 0; e < a; e++) {
		let [a, o] = i[e];
		d(o, h(t, a), n, r);
	}
}, h = (e, t) => {
	let i = e, a = t.split(r), o = a.length;
	for (let e = 0; e < o; e++) {
		let t = a[e], r = i.nextPart.get(t);
		r || (r = n(), i.nextPart.set(t, r)), i = r;
	}
	return i;
}, te = (e) => "isThemeGetter" in e && e.isThemeGetter === !0, ne = (e) => {
	if (e < 1) return {
		get: () => void 0,
		set: () => {}
	};
	let t = 0, n = Object.create(null), r = Object.create(null), i = (i, a) => {
		n[i] = a, t++, t > e && (t = 0, r = n, n = Object.create(null));
	};
	return {
		get(e) {
			let t = n[e];
			if (t !== void 0) return t;
			if ((t = r[e]) !== void 0) return i(e, t), t;
		},
		set(e, t) {
			e in n ? n[e] = t : i(e, t);
		}
	};
}, g = "!", _ = ":", v = [], y = (e, t, n, r, i) => ({
	modifiers: e,
	hasImportantModifier: t,
	baseClassName: n,
	maybePostfixModifierPosition: r,
	isExternal: i
}), re = (e) => {
	let { prefix: t, experimentalParseClassName: n } = e, r = (e) => {
		let t = [], n = 0, r = 0, i = 0, a, o = e.length;
		for (let s = 0; s < o; s++) {
			let o = e[s];
			if (n === 0 && r === 0) {
				if (o === _) {
					t.push(e.slice(i, s)), i = s + 1;
					continue;
				}
				if (o === "/") {
					a = s;
					continue;
				}
			}
			o === "[" ? n++ : o === "]" ? n-- : o === "(" ? r++ : o === ")" && r--;
		}
		let s = t.length === 0 ? e : e.slice(i), c = s, l = !1;
		s.endsWith(g) ? (c = s.slice(0, -1), l = !0) : s.startsWith(g) && (c = s.slice(1), l = !0);
		let u = a && a > i ? a - i : void 0;
		return y(t, l, c, u);
	};
	if (t) {
		let e = t + _, n = r;
		r = (t) => t.startsWith(e) ? n(t.slice(e.length)) : y(v, !1, t, void 0, !0);
	}
	if (n) {
		let e = r;
		r = (t) => n({
			className: t,
			parseClassName: e
		});
	}
	return r;
}, b = (e) => {
	let t = /* @__PURE__ */ new Map();
	return e.orderSensitiveModifiers.forEach((e, n) => {
		t.set(e, 1e6 + n);
	}), (e) => {
		let n = [], r = [];
		for (let i = 0; i < e.length; i++) {
			let a = e[i], o = a[0] === "[", s = t.has(a);
			o || s ? (r.length > 0 && (r.sort(), n.push(...r), r = []), n.push(a)) : r.push(a);
		}
		return r.length > 0 && (r.sort(), n.push(...r)), n;
	};
}, x = (e) => ({
	cache: ne(e.cacheSize),
	parseClassName: re(e),
	sortModifiers: b(e),
	postfixLookupClassGroupIds: ie(e),
	...o(e)
}), ie = (e) => {
	let t = Object.create(null), n = e.postfixLookupClassGroups;
	if (n) for (let e = 0; e < n.length; e++) t[n[e]] = !0;
	return t;
}, ae = /\s+/, S = (e, t) => {
	let { parseClassName: n, getClassGroupId: r, getConflictingClassGroupIds: i, sortModifiers: a, postfixLookupClassGroupIds: o } = t, s = [], c = e.trim().split(ae), l = "";
	for (let e = c.length - 1; e >= 0; --e) {
		let t = c[e], { isExternal: u, modifiers: d, hasImportantModifier: ee, baseClassName: f, maybePostfixModifierPosition: p } = n(t);
		if (u) {
			l = t + (l.length > 0 ? " " + l : l);
			continue;
		}
		let m = !!p, h;
		if (m) {
			h = r(f.substring(0, p));
			let e = h && o[h] ? r(f) : void 0;
			e && e !== h && (h = e, m = !1);
		} else h = r(f);
		if (!h) {
			if (!m || (h = r(f), !h)) {
				l = t + (l.length > 0 ? " " + l : l);
				continue;
			}
			m = !1;
		}
		let te = d.length === 0 ? "" : d.length === 1 ? d[0] : a(d).join(":"), ne = ee ? te + g : te, _ = ne + h;
		if (s.indexOf(_) > -1) continue;
		s.push(_);
		let v = i(h, m);
		for (let e = 0; e < v.length; ++e) {
			let t = v[e];
			s.push(ne + t);
		}
		l = t + (l.length > 0 ? " " + l : l);
	}
	return l;
}, C = (...e) => {
	let t = 0, n, r, i = "";
	for (; t < e.length;) (n = e[t++]) && (r = w(n)) && (i && (i += " "), i += r);
	return i;
}, w = (e) => {
	if (typeof e == "string") return e;
	let t, n = "";
	for (let r = 0; r < e.length; r++) e[r] && (t = w(e[r])) && (n && (n += " "), n += t);
	return n;
}, T = (e, ...t) => {
	let n, r, i, a, o = (o) => (n = x(t.reduce((e, t) => t(e), e())), r = n.cache.get, i = n.cache.set, a = s, s(o)), s = (e) => {
		let t = r(e);
		if (t) return t;
		let a = S(e, n);
		return i(e, a), a;
	};
	return a = o, (...e) => a(C(...e));
}, E = [], D = (e) => {
	let t = (t) => t[e] || E;
	return t.isThemeGetter = !0, t;
}, O = /^\[(?:(\w[\w-]*):)?(.+)\]$/i, k = /^\((?:(\w[\w-]*):)?(.+)\)$/i, A = /^\d+(?:\.\d+)?\/\d+(?:\.\d+)?$/, j = /^(\d+(\.\d+)?)?(xs|sm|md|lg|xl)$/, oe = /\d+(%|px|r?em|[sdl]?v([hwib]|min|max)|pt|pc|in|cm|mm|cap|ch|ex|r?lh|cq(w|h|i|b|min|max))|\b(calc|min|max|clamp)\(.+\)|^0$/, se = /^(rgba?|hsla?|hwb|(ok)?(lab|lch)|color-mix)\(.+\)$/, ce = /^(inset_)?-?((\d+)?\.?(\d+)[a-z]+|0)_-?((\d+)?\.?(\d+)[a-z]+|0)/, M = /^(url|image|image-set|cross-fade|element|(repeating-)?(linear|radial|conic)-gradient)\(.+\)$/, N = (e) => A.test(e), P = (e) => !!e && !Number.isNaN(Number(e)), F = (e) => !!e && Number.isInteger(Number(e)), I = (e) => e.endsWith("%") && P(e.slice(0, -1)), L = (e) => j.test(e), le = () => !0, R = (e) => oe.test(e) && !se.test(e), z = () => !1, B = (e) => ce.test(e), ue = (e) => M.test(e), de = (e) => !V(e) && !W(e), fe = (e) => e.startsWith("@container") && (e[10] === "/" && e[11] !== void 0 || e[11] === "s" && e[16] !== void 0 && e.startsWith("-size/", 10) || e[11] === "n" && e[18] !== void 0 && e.startsWith("-normal/", 10)), pe = (e) => q(e, Z, z), V = (e) => O.test(e), H = (e) => q(e, Q, R), me = (e) => q(e, we, P), he = (e) => q(e, Ee, le), ge = (e) => q(e, Te, z), _e = (e) => q(e, Y, z), ve = (e) => q(e, X, ue), U = (e) => q(e, De, B), W = (e) => k.test(e), G = (e) => J(e, Q), ye = (e) => J(e, Te), be = (e) => J(e, Y), xe = (e) => J(e, Z), Se = (e) => J(e, X), K = (e) => J(e, De, !0), Ce = (e) => J(e, Ee, !0), q = (e, t, n) => {
	let r = O.exec(e);
	return r ? r[1] ? t(r[1]) : n(r[2]) : !1;
}, J = (e, t, n = !1) => {
	let r = k.exec(e);
	return r ? r[1] ? t(r[1]) : n : !1;
}, Y = (e) => e === "position" || e === "percentage", X = (e) => e === "image" || e === "url", Z = (e) => e === "length" || e === "size" || e === "bg-size", Q = (e) => e === "length", we = (e) => e === "number", Te = (e) => e === "family-name", Ee = (e) => e === "number" || e === "weight", De = (e) => e === "shadow", Oe = /*#__PURE__*/ Object.defineProperty({
	__proto__: null,
	isAny: le,
	isAnyNonArbitrary: de,
	isArbitraryFamilyName: ge,
	isArbitraryImage: ve,
	isArbitraryLength: H,
	isArbitraryNumber: me,
	isArbitraryPosition: _e,
	isArbitraryShadow: U,
	isArbitrarySize: pe,
	isArbitraryValue: V,
	isArbitraryVariable: W,
	isArbitraryVariableFamilyName: ye,
	isArbitraryVariableImage: Se,
	isArbitraryVariableLength: G,
	isArbitraryVariablePosition: be,
	isArbitraryVariableShadow: K,
	isArbitraryVariableSize: xe,
	isArbitraryVariableWeight: Ce,
	isArbitraryWeight: he,
	isFraction: N,
	isInteger: F,
	isNamedContainerQuery: fe,
	isNumber: P,
	isPercent: I,
	isTshirtSize: L
}, Symbol.toStringTag, { value: "Module" }), ke = () => {
	let e = D("color"), t = D("font"), n = D("text"), r = D("font-weight"), i = D("tracking"), a = D("leading"), o = D("breakpoint"), s = D("container"), c = D("spacing"), l = D("radius"), u = D("shadow"), d = D("inset-shadow"), ee = D("text-shadow"), f = D("drop-shadow"), p = D("blur"), m = D("perspective"), h = D("aspect"), te = D("ease"), ne = D("animate"), g = () => [
		"auto",
		"avoid",
		"all",
		"avoid-page",
		"page",
		"left",
		"right",
		"column"
	], _ = () => [
		"center",
		"top",
		"bottom",
		"left",
		"right",
		"top-left",
		"left-top",
		"top-right",
		"right-top",
		"bottom-right",
		"right-bottom",
		"bottom-left",
		"left-bottom"
	], v = () => [
		..._(),
		W,
		V
	], y = () => [
		"auto",
		"hidden",
		"clip",
		"visible",
		"scroll"
	], re = () => [
		"auto",
		"contain",
		"none"
	], b = () => [
		W,
		V,
		c
	], x = () => [
		N,
		"full",
		"auto",
		...b()
	], ie = () => [
		F,
		"none",
		"subgrid",
		W,
		V
	], ae = () => [
		"auto",
		{ span: [
			"full",
			F,
			W,
			V
		] },
		F,
		W,
		V
	], S = () => [
		F,
		"auto",
		W,
		V
	], C = () => [
		"auto",
		"min",
		"max",
		"fr",
		W,
		V
	], w = () => [
		"start",
		"end",
		"center",
		"between",
		"around",
		"evenly",
		"stretch",
		"baseline",
		"center-safe",
		"end-safe"
	], T = () => [
		"start",
		"end",
		"center",
		"stretch",
		"center-safe",
		"end-safe"
	], E = () => ["auto", ...b()], O = () => [
		N,
		"auto",
		"full",
		"dvw",
		"dvh",
		"lvw",
		"lvh",
		"svw",
		"svh",
		"min",
		"max",
		"fit",
		...b()
	], k = () => [
		N,
		"screen",
		"full",
		"dvw",
		"lvw",
		"svw",
		"min",
		"max",
		"fit",
		...b()
	], A = () => [
		N,
		"screen",
		"full",
		"lh",
		"dvh",
		"lvh",
		"svh",
		"min",
		"max",
		"fit",
		...b()
	], j = () => [
		e,
		W,
		V
	], oe = () => [
		..._(),
		be,
		_e,
		{ position: [W, V] }
	], se = () => ["no-repeat", { repeat: [
		"",
		"x",
		"y",
		"space",
		"round"
	] }], ce = () => [
		"auto",
		"cover",
		"contain",
		xe,
		pe,
		{ size: [W, V] }
	], M = () => [
		I,
		G,
		H
	], R = () => [
		"",
		"none",
		"full",
		l,
		W,
		V
	], z = () => [
		"",
		P,
		G,
		H
	], B = () => [
		"solid",
		"dashed",
		"dotted",
		"double"
	], ue = () => [
		"normal",
		"multiply",
		"screen",
		"overlay",
		"darken",
		"lighten",
		"color-dodge",
		"color-burn",
		"hard-light",
		"soft-light",
		"difference",
		"exclusion",
		"hue",
		"saturation",
		"color",
		"luminosity"
	], q = () => [
		P,
		I,
		be,
		_e
	], J = () => [
		"",
		"none",
		p,
		W,
		V
	], Y = () => [
		"none",
		P,
		W,
		V
	], X = () => [
		"none",
		P,
		W,
		V
	], Z = () => [
		P,
		W,
		V
	], Q = () => [
		N,
		"full",
		...b()
	];
	return {
		cacheSize: 500,
		theme: {
			animate: [
				"spin",
				"ping",
				"pulse",
				"bounce"
			],
			aspect: ["video"],
			blur: [L],
			breakpoint: [L],
			color: [le],
			container: [L],
			"drop-shadow": [L],
			ease: [
				"in",
				"out",
				"in-out"
			],
			font: [de],
			"font-weight": [
				"thin",
				"extralight",
				"light",
				"normal",
				"medium",
				"semibold",
				"bold",
				"extrabold",
				"black"
			],
			"inset-shadow": [L],
			leading: [
				"none",
				"tight",
				"snug",
				"normal",
				"relaxed",
				"loose"
			],
			perspective: [
				"dramatic",
				"near",
				"normal",
				"midrange",
				"distant",
				"none"
			],
			radius: [L],
			shadow: [L],
			spacing: ["px", P],
			text: [L],
			"text-shadow": [L],
			tracking: [
				"tighter",
				"tight",
				"normal",
				"wide",
				"wider",
				"widest"
			]
		},
		classGroups: {
			aspect: [{ aspect: [
				"auto",
				"square",
				N,
				V,
				W,
				h
			] }],
			container: ["container"],
			"container-type": [{ "@container": [
				"",
				"normal",
				"size",
				W,
				V
			] }],
			"container-named": [fe],
			columns: [{ columns: [
				P,
				V,
				W,
				s
			] }],
			"break-after": [{ "break-after": g() }],
			"break-before": [{ "break-before": g() }],
			"break-inside": [{ "break-inside": [
				"auto",
				"avoid",
				"avoid-page",
				"avoid-column"
			] }],
			"box-decoration": [{ "box-decoration": ["slice", "clone"] }],
			box: [{ box: ["border", "content"] }],
			display: [
				"block",
				"inline-block",
				"inline",
				"flex",
				"inline-flex",
				"table",
				"inline-table",
				"table-caption",
				"table-cell",
				"table-column",
				"table-column-group",
				"table-footer-group",
				"table-header-group",
				"table-row-group",
				"table-row",
				"flow-root",
				"grid",
				"inline-grid",
				"contents",
				"list-item",
				"hidden"
			],
			sr: ["sr-only", "not-sr-only"],
			float: [{ float: [
				"right",
				"left",
				"none",
				"start",
				"end"
			] }],
			clear: [{ clear: [
				"left",
				"right",
				"both",
				"none",
				"start",
				"end"
			] }],
			isolation: ["isolate", "isolation-auto"],
			"object-fit": [{ object: [
				"contain",
				"cover",
				"fill",
				"none",
				"scale-down"
			] }],
			"object-position": [{ object: v() }],
			overflow: [{ overflow: y() }],
			"overflow-x": [{ "overflow-x": y() }],
			"overflow-y": [{ "overflow-y": y() }],
			overscroll: [{ overscroll: re() }],
			"overscroll-x": [{ "overscroll-x": re() }],
			"overscroll-y": [{ "overscroll-y": re() }],
			position: [
				"static",
				"fixed",
				"absolute",
				"relative",
				"sticky"
			],
			inset: [{ inset: x() }],
			"inset-x": [{ "inset-x": x() }],
			"inset-y": [{ "inset-y": x() }],
			start: [{
				"inset-s": x(),
				start: x()
			}],
			end: [{
				"inset-e": x(),
				end: x()
			}],
			"inset-bs": [{ "inset-bs": x() }],
			"inset-be": [{ "inset-be": x() }],
			top: [{ top: x() }],
			right: [{ right: x() }],
			bottom: [{ bottom: x() }],
			left: [{ left: x() }],
			visibility: [
				"visible",
				"invisible",
				"collapse"
			],
			z: [{ z: [
				F,
				"auto",
				W,
				V
			] }],
			basis: [{ basis: [
				N,
				"full",
				"auto",
				s,
				...b()
			] }],
			"flex-direction": [{ flex: [
				"row",
				"row-reverse",
				"col",
				"col-reverse"
			] }],
			"flex-wrap": [{ flex: [
				"nowrap",
				"wrap",
				"wrap-reverse"
			] }],
			flex: [{ flex: [
				P,
				N,
				"auto",
				"initial",
				"none",
				V
			] }],
			grow: [{ grow: [
				"",
				P,
				W,
				V
			] }],
			shrink: [{ shrink: [
				"",
				P,
				W,
				V
			] }],
			order: [{ order: [
				F,
				"first",
				"last",
				"none",
				W,
				V
			] }],
			"grid-cols": [{ "grid-cols": ie() }],
			"col-start-end": [{ col: ae() }],
			"col-start": [{ "col-start": S() }],
			"col-end": [{ "col-end": S() }],
			"grid-rows": [{ "grid-rows": ie() }],
			"row-start-end": [{ row: ae() }],
			"row-start": [{ "row-start": S() }],
			"row-end": [{ "row-end": S() }],
			"grid-flow": [{ "grid-flow": [
				"row",
				"col",
				"dense",
				"row-dense",
				"col-dense"
			] }],
			"auto-cols": [{ "auto-cols": C() }],
			"auto-rows": [{ "auto-rows": C() }],
			gap: [{ gap: b() }],
			"gap-x": [{ "gap-x": b() }],
			"gap-y": [{ "gap-y": b() }],
			"justify-content": [{ justify: [...w(), "normal"] }],
			"justify-items": [{ "justify-items": [...T(), "normal"] }],
			"justify-self": [{ "justify-self": ["auto", ...T()] }],
			"align-content": [{ content: ["normal", ...w()] }],
			"align-items": [{ items: [...T(), { baseline: ["", "last"] }] }],
			"align-self": [{ self: [
				"auto",
				...T(),
				{ baseline: ["", "last"] }
			] }],
			"place-content": [{ "place-content": w() }],
			"place-items": [{ "place-items": [...T(), "baseline"] }],
			"place-self": [{ "place-self": ["auto", ...T()] }],
			p: [{ p: b() }],
			px: [{ px: b() }],
			py: [{ py: b() }],
			ps: [{ ps: b() }],
			pe: [{ pe: b() }],
			pbs: [{ pbs: b() }],
			pbe: [{ pbe: b() }],
			pt: [{ pt: b() }],
			pr: [{ pr: b() }],
			pb: [{ pb: b() }],
			pl: [{ pl: b() }],
			m: [{ m: E() }],
			mx: [{ mx: E() }],
			my: [{ my: E() }],
			ms: [{ ms: E() }],
			me: [{ me: E() }],
			mbs: [{ mbs: E() }],
			mbe: [{ mbe: E() }],
			mt: [{ mt: E() }],
			mr: [{ mr: E() }],
			mb: [{ mb: E() }],
			ml: [{ ml: E() }],
			"space-x": [{ "space-x": b() }],
			"space-x-reverse": ["space-x-reverse"],
			"space-y": [{ "space-y": b() }],
			"space-y-reverse": ["space-y-reverse"],
			size: [{ size: O() }],
			"inline-size": [{ inline: ["auto", ...k()] }],
			"min-inline-size": [{ "min-inline": ["auto", ...k()] }],
			"max-inline-size": [{ "max-inline": ["none", ...k()] }],
			"block-size": [{ block: ["auto", ...A()] }],
			"min-block-size": [{ "min-block": ["auto", ...A()] }],
			"max-block-size": [{ "max-block": ["none", ...A()] }],
			w: [{ w: [
				s,
				"screen",
				...O()
			] }],
			"min-w": [{ "min-w": [
				s,
				"screen",
				"none",
				...O()
			] }],
			"max-w": [{ "max-w": [
				s,
				"screen",
				"none",
				"prose",
				{ screen: [o] },
				...O()
			] }],
			h: [{ h: [
				"screen",
				"lh",
				...O()
			] }],
			"min-h": [{ "min-h": [
				"screen",
				"lh",
				"none",
				...O()
			] }],
			"max-h": [{ "max-h": [
				"screen",
				"lh",
				...O()
			] }],
			"font-size": [{ text: [
				"base",
				n,
				G,
				H
			] }],
			"font-smoothing": ["antialiased", "subpixel-antialiased"],
			"font-style": ["italic", "not-italic"],
			"font-weight": [{ font: [
				r,
				Ce,
				he
			] }],
			"font-stretch": [{ "font-stretch": [
				"ultra-condensed",
				"extra-condensed",
				"condensed",
				"semi-condensed",
				"normal",
				"semi-expanded",
				"expanded",
				"extra-expanded",
				"ultra-expanded",
				I,
				V
			] }],
			"font-family": [{ font: [
				ye,
				ge,
				t
			] }],
			"font-features": [{ "font-features": [V] }],
			"fvn-normal": ["normal-nums"],
			"fvn-ordinal": ["ordinal"],
			"fvn-slashed-zero": ["slashed-zero"],
			"fvn-figure": ["lining-nums", "oldstyle-nums"],
			"fvn-spacing": ["proportional-nums", "tabular-nums"],
			"fvn-fraction": ["diagonal-fractions", "stacked-fractions"],
			tracking: [{ tracking: [
				i,
				W,
				V
			] }],
			"line-clamp": [{ "line-clamp": [
				P,
				"none",
				W,
				me
			] }],
			leading: [{ leading: [a, ...b()] }],
			"list-image": [{ "list-image": [
				"none",
				W,
				V
			] }],
			"list-style-position": [{ list: ["inside", "outside"] }],
			"list-style-type": [{ list: [
				"disc",
				"decimal",
				"none",
				W,
				V
			] }],
			"text-alignment": [{ text: [
				"left",
				"center",
				"right",
				"justify",
				"start",
				"end"
			] }],
			"placeholder-color": [{ placeholder: j() }],
			"text-color": [{ text: j() }],
			"text-decoration": [
				"underline",
				"overline",
				"line-through",
				"no-underline"
			],
			"text-decoration-style": [{ decoration: [...B(), "wavy"] }],
			"text-decoration-thickness": [{ decoration: [
				P,
				"from-font",
				"auto",
				W,
				H
			] }],
			"text-decoration-color": [{ decoration: j() }],
			"underline-offset": [{ "underline-offset": [
				P,
				"auto",
				W,
				V
			] }],
			"text-transform": [
				"uppercase",
				"lowercase",
				"capitalize",
				"normal-case"
			],
			"text-overflow": [
				"truncate",
				"text-ellipsis",
				"text-clip"
			],
			"text-wrap": [{ text: [
				"wrap",
				"nowrap",
				"balance",
				"pretty"
			] }],
			indent: [{ indent: b() }],
			"tab-size": [{ tab: [
				F,
				W,
				V
			] }],
			"vertical-align": [{ align: [
				"baseline",
				"top",
				"middle",
				"bottom",
				"text-top",
				"text-bottom",
				"sub",
				"super",
				W,
				V
			] }],
			whitespace: [{ whitespace: [
				"normal",
				"nowrap",
				"pre",
				"pre-line",
				"pre-wrap",
				"break-spaces"
			] }],
			break: [{ break: [
				"normal",
				"words",
				"all",
				"keep"
			] }],
			wrap: [{ wrap: [
				"break-word",
				"anywhere",
				"normal"
			] }],
			hyphens: [{ hyphens: [
				"none",
				"manual",
				"auto"
			] }],
			content: [{ content: [
				"none",
				W,
				V
			] }],
			"bg-attachment": [{ bg: [
				"fixed",
				"local",
				"scroll"
			] }],
			"bg-clip": [{ "bg-clip": [
				"border",
				"padding",
				"content",
				"text"
			] }],
			"bg-origin": [{ "bg-origin": [
				"border",
				"padding",
				"content"
			] }],
			"bg-position": [{ bg: oe() }],
			"bg-repeat": [{ bg: se() }],
			"bg-size": [{ bg: ce() }],
			"bg-image": [{ bg: [
				"none",
				{
					linear: [
						{ to: [
							"t",
							"tr",
							"r",
							"br",
							"b",
							"bl",
							"l",
							"tl"
						] },
						F,
						W,
						V
					],
					radial: [
						"",
						W,
						V
					],
					conic: [
						F,
						W,
						V
					]
				},
				Se,
				ve
			] }],
			"bg-color": [{ bg: j() }],
			"gradient-from-pos": [{ from: M() }],
			"gradient-via-pos": [{ via: M() }],
			"gradient-to-pos": [{ to: M() }],
			"gradient-from": [{ from: j() }],
			"gradient-via": [{ via: j() }],
			"gradient-to": [{ to: j() }],
			rounded: [{ rounded: R() }],
			"rounded-s": [{ "rounded-s": R() }],
			"rounded-e": [{ "rounded-e": R() }],
			"rounded-t": [{ "rounded-t": R() }],
			"rounded-r": [{ "rounded-r": R() }],
			"rounded-b": [{ "rounded-b": R() }],
			"rounded-l": [{ "rounded-l": R() }],
			"rounded-ss": [{ "rounded-ss": R() }],
			"rounded-se": [{ "rounded-se": R() }],
			"rounded-ee": [{ "rounded-ee": R() }],
			"rounded-es": [{ "rounded-es": R() }],
			"rounded-tl": [{ "rounded-tl": R() }],
			"rounded-tr": [{ "rounded-tr": R() }],
			"rounded-br": [{ "rounded-br": R() }],
			"rounded-bl": [{ "rounded-bl": R() }],
			"border-w": [{ border: z() }],
			"border-w-x": [{ "border-x": z() }],
			"border-w-y": [{ "border-y": z() }],
			"border-w-s": [{ "border-s": z() }],
			"border-w-e": [{ "border-e": z() }],
			"border-w-bs": [{ "border-bs": z() }],
			"border-w-be": [{ "border-be": z() }],
			"border-w-t": [{ "border-t": z() }],
			"border-w-r": [{ "border-r": z() }],
			"border-w-b": [{ "border-b": z() }],
			"border-w-l": [{ "border-l": z() }],
			"divide-x": [{ "divide-x": z() }],
			"divide-x-reverse": ["divide-x-reverse"],
			"divide-y": [{ "divide-y": z() }],
			"divide-y-reverse": ["divide-y-reverse"],
			"border-style": [{ border: [
				...B(),
				"hidden",
				"none"
			] }],
			"divide-style": [{ divide: [
				...B(),
				"hidden",
				"none"
			] }],
			"border-color": [{ border: j() }],
			"border-color-x": [{ "border-x": j() }],
			"border-color-y": [{ "border-y": j() }],
			"border-color-s": [{ "border-s": j() }],
			"border-color-e": [{ "border-e": j() }],
			"border-color-bs": [{ "border-bs": j() }],
			"border-color-be": [{ "border-be": j() }],
			"border-color-t": [{ "border-t": j() }],
			"border-color-r": [{ "border-r": j() }],
			"border-color-b": [{ "border-b": j() }],
			"border-color-l": [{ "border-l": j() }],
			"divide-color": [{ divide: j() }],
			"outline-style": [{ outline: [
				...B(),
				"none",
				"hidden"
			] }],
			"outline-offset": [{ "outline-offset": [
				P,
				W,
				V
			] }],
			"outline-w": [{ outline: [
				"",
				P,
				G,
				H
			] }],
			"outline-color": [{ outline: j() }],
			shadow: [{ shadow: [
				"",
				"none",
				u,
				K,
				U
			] }],
			"shadow-color": [{ shadow: j() }],
			"inset-shadow": [{ "inset-shadow": [
				"none",
				d,
				K,
				U
			] }],
			"inset-shadow-color": [{ "inset-shadow": j() }],
			"ring-w": [{ ring: z() }],
			"ring-w-inset": ["ring-inset"],
			"ring-color": [{ ring: j() }],
			"ring-offset-w": [{ "ring-offset": [P, H] }],
			"ring-offset-color": [{ "ring-offset": j() }],
			"inset-ring-w": [{ "inset-ring": z() }],
			"inset-ring-color": [{ "inset-ring": j() }],
			"text-shadow": [{ "text-shadow": [
				"none",
				ee,
				K,
				U
			] }],
			"text-shadow-color": [{ "text-shadow": j() }],
			opacity: [{ opacity: [
				P,
				W,
				V
			] }],
			"mix-blend": [{ "mix-blend": [
				...ue(),
				"plus-darker",
				"plus-lighter"
			] }],
			"bg-blend": [{ "bg-blend": ue() }],
			"mask-clip": [{ "mask-clip": [
				"border",
				"padding",
				"content",
				"fill",
				"stroke",
				"view"
			] }, "mask-no-clip"],
			"mask-composite": [{ mask: [
				"add",
				"subtract",
				"intersect",
				"exclude"
			] }],
			"mask-image-linear-pos": [{ "mask-linear": [P] }],
			"mask-image-linear-from-pos": [{ "mask-linear-from": q() }],
			"mask-image-linear-to-pos": [{ "mask-linear-to": q() }],
			"mask-image-linear-from-color": [{ "mask-linear-from": j() }],
			"mask-image-linear-to-color": [{ "mask-linear-to": j() }],
			"mask-image-t-from-pos": [{ "mask-t-from": q() }],
			"mask-image-t-to-pos": [{ "mask-t-to": q() }],
			"mask-image-t-from-color": [{ "mask-t-from": j() }],
			"mask-image-t-to-color": [{ "mask-t-to": j() }],
			"mask-image-r-from-pos": [{ "mask-r-from": q() }],
			"mask-image-r-to-pos": [{ "mask-r-to": q() }],
			"mask-image-r-from-color": [{ "mask-r-from": j() }],
			"mask-image-r-to-color": [{ "mask-r-to": j() }],
			"mask-image-b-from-pos": [{ "mask-b-from": q() }],
			"mask-image-b-to-pos": [{ "mask-b-to": q() }],
			"mask-image-b-from-color": [{ "mask-b-from": j() }],
			"mask-image-b-to-color": [{ "mask-b-to": j() }],
			"mask-image-l-from-pos": [{ "mask-l-from": q() }],
			"mask-image-l-to-pos": [{ "mask-l-to": q() }],
			"mask-image-l-from-color": [{ "mask-l-from": j() }],
			"mask-image-l-to-color": [{ "mask-l-to": j() }],
			"mask-image-x-from-pos": [{ "mask-x-from": q() }],
			"mask-image-x-to-pos": [{ "mask-x-to": q() }],
			"mask-image-x-from-color": [{ "mask-x-from": j() }],
			"mask-image-x-to-color": [{ "mask-x-to": j() }],
			"mask-image-y-from-pos": [{ "mask-y-from": q() }],
			"mask-image-y-to-pos": [{ "mask-y-to": q() }],
			"mask-image-y-from-color": [{ "mask-y-from": j() }],
			"mask-image-y-to-color": [{ "mask-y-to": j() }],
			"mask-image-radial": [{ "mask-radial": [W, V] }],
			"mask-image-radial-from-pos": [{ "mask-radial-from": q() }],
			"mask-image-radial-to-pos": [{ "mask-radial-to": q() }],
			"mask-image-radial-from-color": [{ "mask-radial-from": j() }],
			"mask-image-radial-to-color": [{ "mask-radial-to": j() }],
			"mask-image-radial-shape": [{ "mask-radial": ["circle", "ellipse"] }],
			"mask-image-radial-size": [{ "mask-radial": [{
				closest: ["side", "corner"],
				farthest: ["side", "corner"]
			}] }],
			"mask-image-radial-pos": [{ "mask-radial-at": _() }],
			"mask-image-conic-pos": [{ "mask-conic": [P] }],
			"mask-image-conic-from-pos": [{ "mask-conic-from": q() }],
			"mask-image-conic-to-pos": [{ "mask-conic-to": q() }],
			"mask-image-conic-from-color": [{ "mask-conic-from": j() }],
			"mask-image-conic-to-color": [{ "mask-conic-to": j() }],
			"mask-mode": [{ mask: [
				"alpha",
				"luminance",
				"match"
			] }],
			"mask-origin": [{ "mask-origin": [
				"border",
				"padding",
				"content",
				"fill",
				"stroke",
				"view"
			] }],
			"mask-position": [{ mask: oe() }],
			"mask-repeat": [{ mask: se() }],
			"mask-size": [{ mask: ce() }],
			"mask-type": [{ "mask-type": ["alpha", "luminance"] }],
			"mask-image": [{ mask: [
				"none",
				W,
				V
			] }],
			filter: [{ filter: [
				"",
				"none",
				W,
				V
			] }],
			blur: [{ blur: J() }],
			brightness: [{ brightness: [
				P,
				W,
				V
			] }],
			contrast: [{ contrast: [
				P,
				W,
				V
			] }],
			"drop-shadow": [{ "drop-shadow": [
				"",
				"none",
				f,
				K,
				U
			] }],
			"drop-shadow-color": [{ "drop-shadow": j() }],
			grayscale: [{ grayscale: [
				"",
				P,
				W,
				V
			] }],
			"hue-rotate": [{ "hue-rotate": [
				P,
				W,
				V
			] }],
			invert: [{ invert: [
				"",
				P,
				W,
				V
			] }],
			saturate: [{ saturate: [
				P,
				W,
				V
			] }],
			sepia: [{ sepia: [
				"",
				P,
				W,
				V
			] }],
			"backdrop-filter": [{ "backdrop-filter": [
				"",
				"none",
				W,
				V
			] }],
			"backdrop-blur": [{ "backdrop-blur": J() }],
			"backdrop-brightness": [{ "backdrop-brightness": [
				P,
				W,
				V
			] }],
			"backdrop-contrast": [{ "backdrop-contrast": [
				P,
				W,
				V
			] }],
			"backdrop-grayscale": [{ "backdrop-grayscale": [
				"",
				P,
				W,
				V
			] }],
			"backdrop-hue-rotate": [{ "backdrop-hue-rotate": [
				P,
				W,
				V
			] }],
			"backdrop-invert": [{ "backdrop-invert": [
				"",
				P,
				W,
				V
			] }],
			"backdrop-opacity": [{ "backdrop-opacity": [
				P,
				W,
				V
			] }],
			"backdrop-saturate": [{ "backdrop-saturate": [
				P,
				W,
				V
			] }],
			"backdrop-sepia": [{ "backdrop-sepia": [
				"",
				P,
				W,
				V
			] }],
			"border-collapse": [{ border: ["collapse", "separate"] }],
			"border-spacing": [{ "border-spacing": b() }],
			"border-spacing-x": [{ "border-spacing-x": b() }],
			"border-spacing-y": [{ "border-spacing-y": b() }],
			"table-layout": [{ table: ["auto", "fixed"] }],
			caption: [{ caption: ["top", "bottom"] }],
			transition: [{ transition: [
				"",
				"all",
				"colors",
				"opacity",
				"shadow",
				"transform",
				"none",
				W,
				V
			] }],
			"transition-behavior": [{ transition: ["normal", "discrete"] }],
			duration: [{ duration: [
				P,
				"initial",
				W,
				V
			] }],
			ease: [{ ease: [
				"linear",
				"initial",
				te,
				W,
				V
			] }],
			delay: [{ delay: [
				P,
				W,
				V
			] }],
			animate: [{ animate: [
				"none",
				ne,
				W,
				V
			] }],
			backface: [{ backface: ["hidden", "visible"] }],
			perspective: [{ perspective: [
				m,
				W,
				V
			] }],
			"perspective-origin": [{ "perspective-origin": v() }],
			rotate: [{ rotate: Y() }],
			"rotate-x": [{ "rotate-x": Y() }],
			"rotate-y": [{ "rotate-y": Y() }],
			"rotate-z": [{ "rotate-z": Y() }],
			scale: [{ scale: X() }],
			"scale-x": [{ "scale-x": X() }],
			"scale-y": [{ "scale-y": X() }],
			"scale-z": [{ "scale-z": X() }],
			"scale-3d": ["scale-3d"],
			skew: [{ skew: Z() }],
			"skew-x": [{ "skew-x": Z() }],
			"skew-y": [{ "skew-y": Z() }],
			transform: [{ transform: [
				W,
				V,
				"",
				"none",
				"gpu",
				"cpu"
			] }],
			"transform-origin": [{ origin: v() }],
			"transform-style": [{ transform: ["3d", "flat"] }],
			translate: [{ translate: Q() }],
			"translate-x": [{ "translate-x": Q() }],
			"translate-y": [{ "translate-y": Q() }],
			"translate-z": [{ "translate-z": Q() }],
			"translate-none": ["translate-none"],
			zoom: [{ zoom: [
				F,
				W,
				V
			] }],
			accent: [{ accent: j() }],
			appearance: [{ appearance: ["none", "auto"] }],
			"caret-color": [{ caret: j() }],
			"color-scheme": [{ scheme: [
				"normal",
				"dark",
				"light",
				"light-dark",
				"only-dark",
				"only-light"
			] }],
			cursor: [{ cursor: [
				"auto",
				"default",
				"pointer",
				"wait",
				"text",
				"move",
				"help",
				"not-allowed",
				"none",
				"context-menu",
				"progress",
				"cell",
				"crosshair",
				"vertical-text",
				"alias",
				"copy",
				"no-drop",
				"grab",
				"grabbing",
				"all-scroll",
				"col-resize",
				"row-resize",
				"n-resize",
				"e-resize",
				"s-resize",
				"w-resize",
				"ne-resize",
				"nw-resize",
				"se-resize",
				"sw-resize",
				"ew-resize",
				"ns-resize",
				"nesw-resize",
				"nwse-resize",
				"zoom-in",
				"zoom-out",
				W,
				V
			] }],
			"field-sizing": [{ "field-sizing": ["fixed", "content"] }],
			"pointer-events": [{ "pointer-events": ["auto", "none"] }],
			resize: [{ resize: [
				"none",
				"",
				"y",
				"x"
			] }],
			"scroll-behavior": [{ scroll: ["auto", "smooth"] }],
			"scrollbar-thumb-color": [{ "scrollbar-thumb": j() }],
			"scrollbar-track-color": [{ "scrollbar-track": j() }],
			"scrollbar-gutter": [{ "scrollbar-gutter": [
				"auto",
				"stable",
				"both"
			] }],
			"scrollbar-w": [{ scrollbar: [
				"auto",
				"thin",
				"none"
			] }],
			"scroll-m": [{ "scroll-m": b() }],
			"scroll-mx": [{ "scroll-mx": b() }],
			"scroll-my": [{ "scroll-my": b() }],
			"scroll-ms": [{ "scroll-ms": b() }],
			"scroll-me": [{ "scroll-me": b() }],
			"scroll-mbs": [{ "scroll-mbs": b() }],
			"scroll-mbe": [{ "scroll-mbe": b() }],
			"scroll-mt": [{ "scroll-mt": b() }],
			"scroll-mr": [{ "scroll-mr": b() }],
			"scroll-mb": [{ "scroll-mb": b() }],
			"scroll-ml": [{ "scroll-ml": b() }],
			"scroll-p": [{ "scroll-p": b() }],
			"scroll-px": [{ "scroll-px": b() }],
			"scroll-py": [{ "scroll-py": b() }],
			"scroll-ps": [{ "scroll-ps": b() }],
			"scroll-pe": [{ "scroll-pe": b() }],
			"scroll-pbs": [{ "scroll-pbs": b() }],
			"scroll-pbe": [{ "scroll-pbe": b() }],
			"scroll-pt": [{ "scroll-pt": b() }],
			"scroll-pr": [{ "scroll-pr": b() }],
			"scroll-pb": [{ "scroll-pb": b() }],
			"scroll-pl": [{ "scroll-pl": b() }],
			"snap-align": [{ snap: [
				"start",
				"end",
				"center",
				"align-none"
			] }],
			"snap-stop": [{ snap: ["normal", "always"] }],
			"snap-type": [{ snap: [
				"none",
				"x",
				"y",
				"both"
			] }],
			"snap-strictness": [{ snap: ["mandatory", "proximity"] }],
			touch: [{ touch: [
				"auto",
				"none",
				"manipulation"
			] }],
			"touch-x": [{ "touch-pan": [
				"x",
				"left",
				"right"
			] }],
			"touch-y": [{ "touch-pan": [
				"y",
				"up",
				"down"
			] }],
			"touch-pz": ["touch-pinch-zoom"],
			select: [{ select: [
				"none",
				"text",
				"all",
				"auto"
			] }],
			"will-change": [{ "will-change": [
				"auto",
				"scroll",
				"contents",
				"transform",
				W,
				V
			] }],
			fill: [{ fill: ["none", ...j()] }],
			"stroke-w": [{ stroke: [
				P,
				G,
				H,
				me
			] }],
			stroke: [{ stroke: ["none", ...j()] }],
			"forced-color-adjust": [{ "forced-color-adjust": ["auto", "none"] }]
		},
		conflictingClassGroups: {
			"container-named": ["container-type"],
			overflow: ["overflow-x", "overflow-y"],
			overscroll: ["overscroll-x", "overscroll-y"],
			inset: [
				"inset-x",
				"inset-y",
				"inset-bs",
				"inset-be",
				"start",
				"end",
				"top",
				"right",
				"bottom",
				"left"
			],
			"inset-x": ["right", "left"],
			"inset-y": ["top", "bottom"],
			flex: [
				"basis",
				"grow",
				"shrink"
			],
			gap: ["gap-x", "gap-y"],
			p: [
				"px",
				"py",
				"ps",
				"pe",
				"pbs",
				"pbe",
				"pt",
				"pr",
				"pb",
				"pl"
			],
			px: ["pr", "pl"],
			py: ["pt", "pb"],
			m: [
				"mx",
				"my",
				"ms",
				"me",
				"mbs",
				"mbe",
				"mt",
				"mr",
				"mb",
				"ml"
			],
			mx: ["mr", "ml"],
			my: ["mt", "mb"],
			size: ["w", "h"],
			"font-size": ["leading"],
			"fvn-normal": [
				"fvn-ordinal",
				"fvn-slashed-zero",
				"fvn-figure",
				"fvn-spacing",
				"fvn-fraction"
			],
			"fvn-ordinal": ["fvn-normal"],
			"fvn-slashed-zero": ["fvn-normal"],
			"fvn-figure": ["fvn-normal"],
			"fvn-spacing": ["fvn-normal"],
			"fvn-fraction": ["fvn-normal"],
			"line-clamp": ["display", "overflow"],
			rounded: [
				"rounded-s",
				"rounded-e",
				"rounded-t",
				"rounded-r",
				"rounded-b",
				"rounded-l",
				"rounded-ss",
				"rounded-se",
				"rounded-ee",
				"rounded-es",
				"rounded-tl",
				"rounded-tr",
				"rounded-br",
				"rounded-bl"
			],
			"rounded-s": ["rounded-ss", "rounded-es"],
			"rounded-e": ["rounded-se", "rounded-ee"],
			"rounded-t": ["rounded-tl", "rounded-tr"],
			"rounded-r": ["rounded-tr", "rounded-br"],
			"rounded-b": ["rounded-br", "rounded-bl"],
			"rounded-l": ["rounded-tl", "rounded-bl"],
			"border-spacing": ["border-spacing-x", "border-spacing-y"],
			"border-w": [
				"border-w-x",
				"border-w-y",
				"border-w-s",
				"border-w-e",
				"border-w-bs",
				"border-w-be",
				"border-w-t",
				"border-w-r",
				"border-w-b",
				"border-w-l"
			],
			"border-w-x": ["border-w-r", "border-w-l"],
			"border-w-y": ["border-w-t", "border-w-b"],
			"border-color": [
				"border-color-x",
				"border-color-y",
				"border-color-s",
				"border-color-e",
				"border-color-bs",
				"border-color-be",
				"border-color-t",
				"border-color-r",
				"border-color-b",
				"border-color-l"
			],
			"border-color-x": ["border-color-r", "border-color-l"],
			"border-color-y": ["border-color-t", "border-color-b"],
			translate: [
				"translate-x",
				"translate-y",
				"translate-none"
			],
			"translate-none": [
				"translate",
				"translate-x",
				"translate-y",
				"translate-z"
			],
			"scroll-m": [
				"scroll-mx",
				"scroll-my",
				"scroll-ms",
				"scroll-me",
				"scroll-mbs",
				"scroll-mbe",
				"scroll-mt",
				"scroll-mr",
				"scroll-mb",
				"scroll-ml"
			],
			"scroll-mx": ["scroll-mr", "scroll-ml"],
			"scroll-my": ["scroll-mt", "scroll-mb"],
			"scroll-p": [
				"scroll-px",
				"scroll-py",
				"scroll-ps",
				"scroll-pe",
				"scroll-pbs",
				"scroll-pbe",
				"scroll-pt",
				"scroll-pr",
				"scroll-pb",
				"scroll-pl"
			],
			"scroll-px": ["scroll-pr", "scroll-pl"],
			"scroll-py": ["scroll-pt", "scroll-pb"],
			touch: [
				"touch-x",
				"touch-y",
				"touch-pz"
			],
			"touch-x": ["touch"],
			"touch-y": ["touch"],
			"touch-pz": ["touch"]
		},
		conflictingClassGroupModifiers: { "font-size": ["leading"] },
		postfixLookupClassGroups: ["container-type"],
		orderSensitiveModifiers: [
			"*",
			"**",
			"after",
			"backdrop",
			"before",
			"details-content",
			"file",
			"first-letter",
			"first-line",
			"marker",
			"placeholder",
			"selection"
		]
	};
}, Ae = (e, { cacheSize: t, prefix: n, experimentalParseClassName: r, extend: i = {}, override: a = {} }) => ($(e, "cacheSize", t), $(e, "prefix", n), $(e, "experimentalParseClassName", r), je(e.theme, a.theme), je(e.classGroups, a.classGroups), je(e.conflictingClassGroups, a.conflictingClassGroups), je(e.conflictingClassGroupModifiers, a.conflictingClassGroupModifiers), $(e, "postfixLookupClassGroups", a.postfixLookupClassGroups), $(e, "orderSensitiveModifiers", a.orderSensitiveModifiers), Me(e.theme, i.theme), Me(e.classGroups, i.classGroups), Me(e.conflictingClassGroups, i.conflictingClassGroups), Me(e.conflictingClassGroupModifiers, i.conflictingClassGroupModifiers), Ne(e, i, "postfixLookupClassGroups"), Ne(e, i, "orderSensitiveModifiers"), e), $ = (e, t, n) => {
	n !== void 0 && (e[t] = n);
}, je = (e, t) => {
	if (t) for (let n in t) $(e, n, t[n]);
}, Me = (e, t) => {
	if (t) for (let n in t) Ne(e, t, n);
}, Ne = (e, t, n) => {
	let r = t[n];
	r !== void 0 && (e[n] = e[n] ? e[n].concat(r) : r);
}, Pe = (e, ...t) => typeof e == "function" ? T(ke, e, ...t) : T(() => Ae(ke(), e), ...t), Fe = /*#__PURE__*/ T(ke);
export { T as createTailwindMerge, Pe as extendTailwindMerge, D as fromTheme, ke as getDefaultConfig, Ae as mergeConfigs, C as twJoin, Fe as twMerge, Oe as validators };

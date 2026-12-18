//! Fixed runs contain only compiler literals and proven fixed placements.
//! Per-request state is four end offsets into the original HTML buffer.
use super::{Content, Html, Render, Uses};
use crate::definition::json_contents;

pub(super) fn plan_id<'a>(prefix: &str, runs: impl IntoIterator<Item = &'a [u8]>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(prefix.as_bytes());
    for run in runs {
        hash.update((run.len() as u64).to_le_bytes());
        hash.update(run);
    }
    format!(
        "{:032x}",
        u128::from_be_bytes(hash.finalize()[..16].try_into().unwrap())
    )
}

struct Run {
    markup: Html,
    json: Vec<u8>,
    projection: Option<String>,
    units: usize,
}

#[doc(hidden)]
pub struct SegmentPlan {
    runs: Box<[Run]>,
    literal_bytes: usize,
    pub(super) uses: Uses,
    safe_json: bool,
    project: bool,
    id: std::sync::OnceLock<String>,
    attributes: bool,
    composed: std::sync::OnceLock<Box<Composition>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Segments {
    pub(super) plan: &'static SegmentPlan,
    ends: [u16; 4],
}

impl SegmentPlan {
    pub fn new<const N: usize>(chunks: [Html; N], attributes: bool) -> Self {
        assert!((2..=5).contains(&N));
        Self::build(chunks.into_iter(), attributes)
    }

    fn build(chunks: impl ExactSizeIterator<Item = Html>, attributes: bool) -> Self {
        let mut literal_bytes = 0;
        let mut safe_json = true;
        let mut project = true;
        let mut uses = Uses::new();
        let runs = chunks
            .map(|markup| {
                uses.join(markup.uses());
                let text = markup.as_str();
                literal_bytes += text.len();
                // A script terminator or comment opener must never straddle
                // a cut. The other direction is covered by matches().
                if let Some(pos) = text.rfind('<') {
                    let tail = &text[pos..];
                    if tail.len() < 8 && "</script"[..tail.len()].eq_ignore_ascii_case(tail) {
                        safe_json = false;
                    }
                }
                let mut json = Vec::with_capacity(text.len());
                json_contents(text, &mut json);
                let needs = crate::ssr::needs_sanitize(text);
                project &= if attributes {
                    !needs
                } else {
                    crate::ssr::independent_run(text)
                };
                let projection = if project && needs {
                    let mut out = String::new();
                    crate::ssr::sanitize_into(text, markup.uses(), &mut out);
                    Some(out)
                } else {
                    None
                };
                Run {
                    units: text.encode_utf16().count(),
                    markup,
                    json,
                    projection,
                }
            })
            .collect();
        Self {
            runs,
            uses,
            literal_bytes,
            safe_json,
            project,
            id: std::sync::OnceLock::new(),
            attributes,
            composed: std::sync::OnceLock::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.literal_bytes + (self.runs.len() - 1) * 24
    }

    pub fn append(&self, index: usize, out: &mut String, uses: &mut Uses, joined: &mut bool) {
        let run = &self.runs[index];
        out.push_str(run.markup.as_str());
        // Only a dynamic child with imports needs its own dependency list.
        // Restore source order around it, including any earlier fixed tags.
        if *joined {
            uses.join(run.markup.uses());
        } else if !uses.is_empty() {
            *joined = true;
            let mut joined = Uses::new();
            for prior in &self.runs[..index] {
                joined.join(prior.markup.uses());
            }
            joined.join(uses);
            joined.join(run.markup.uses());
            *uses = joined;
        }
    }

    pub(super) fn bind(&'static self, text: &str, ends: [usize; 4]) -> Option<Segments> {
        if !self.safe_json || text.len() > u16::MAX as usize {
            return None;
        }
        let parts = Segments {
            plan: self,
            ends: ends.map(|end| end as u16),
        };
        parts.matches(text).then_some(parts)
    }
}

impl Segments {
    // Render implementations may mutate the buffer, and a response layer
    // may replace it. Check the literal ranges and UTF-8 boundaries before
    // using offsets. Markup, bindings and raw children use normal rendering.
    pub(super) fn matches(&self, mut text: &str) -> bool {
        let total = text.len();
        for (index, run) in self.plan.runs.iter().enumerate() {
            let Some(tail) = text.strip_prefix(run.markup.as_str()) else {
                return false;
            };
            if index + 1 == self.plan.runs.len() {
                return tail.is_empty();
            }
            let Some(n) = (self.ends[index] as usize).checked_sub(total - tail.len()) else {
                return false;
            };
            let Some((value, rest)) = tail.split_at_checked(n) else {
                return false;
            };
            if memchr::memchr3(b'<', b'{', b'}', value.as_bytes()).is_some()
                || crate::ssr::has_pp_prefix(value.as_bytes())
            {
                return false;
            }
            text = rest;
        }
        false
    }

    fn visit(&self, text: &str, mut emit: impl FnMut(&Run, Option<&str>)) {
        let mut cursor = 0;
        let (last, runs) = self.plan.runs.split_last().unwrap();
        for (run, end) in runs.iter().zip(self.ends) {
            cursor += run.markup.as_str().len();
            emit(run, Some(&text[cursor..usize::from(end)]));
            cursor = usize::from(end);
        }
        emit(last, None);
    }

    // A build change or different static run invalidates the browser hint.
    // No request data participates in the id. Only advertise plans large
    // enough to recover the extra wire metadata on a subsequent navigation.
    pub(crate) fn wire(&self, text: &str, out: &mut Vec<u8>) {
        use std::io::Write;
        let id = crate::assets::active_prefix()
            .filter(|_| self.plan.literal_bytes >= 160)
            .map(|prefix| {
                self.plan.id.get_or_init(|| {
                    plan_id(prefix, self.plan.runs.iter().map(|run| run.json.as_slice()))
                })
            });
        if let Some(id) = id
            && crate::ssr::negotiated(Some(id))
        {
            write!(out, r#""plan":["{id}"],"values":["#).unwrap();
            let mut first = true;
            self.visit(text, |_, value| {
                let Some(value) = value else { return };
                if !first {
                    out.push(b',');
                }
                first = false;
                crate::definition::json_string(value, out);
            });
            out.push(b']');
            return;
        }
        out.extend_from_slice(br#""template":""#);
        self.json(text, out);
        out.push(b'"');
        if let Some(id) = id {
            write!(out, r#","plan":["{id}""#).unwrap();
            self.visit(text, |run, value| {
                write!(out, ",{}", run.units).unwrap();
                if let Some(value) = value {
                    write!(out, ",{}", value.encode_utf16().count()).unwrap();
                }
            });
            out.push(b']');
        }
    }

    pub(crate) fn json(&self, text: &str, out: &mut Vec<u8>) {
        self.visit(text, |run, value| {
            out.extend_from_slice(&run.json);
            if let Some(value) = value {
                json_contents(value, out);
            }
        });
    }

    pub(crate) fn ssr(&self, text: &str, out: &mut String) -> bool {
        if !self.plan.project {
            return false;
        }
        self.visit(text, |run, value| {
            out.push_str(
                run.projection
                    .as_deref()
                    .unwrap_or_else(|| run.markup.as_str()),
            );
            if let Some(value) = value {
                out.push_str(value);
            }
        });
        true
    }
}

// Cache at most one composition per parent site. Only immutable runs
// enter this cache. Different branches still render their actual markup.
struct Composition {
    children: [Option<&'static SegmentPlan>; 4],
    plan: SegmentPlan,
}

#[doc(hidden)]
#[derive(Default)]
pub struct Nested([Option<Segments>; 4]);

impl Nested {
    pub fn write<T: Render + ?Sized>(
        &mut self,
        index: usize,
        child: &T,
        out: &mut String,
        uses: &mut Uses,
    ) {
        self.0[index] = child.__rahti_markup().and_then(Html::segments).copied();
        crate::definition::used(child, uses).render_into(out);
    }

    pub fn finish(
        self,
        text: String,
        uses: Uses,
        parent: Option<&'static SegmentPlan>,
        ends: [usize; 4],
    ) -> Html {
        let Some(parent) = parent else {
            return Html::__using(text, uses);
        };
        if self.0.iter().all(Option::is_none) {
            return Html::__segmented(text, uses, Some(parent), ends);
        }
        if let Some(parts) = self.compose(parent, ends, &text)
            && (uses.is_empty()
                || uses
                    .iter()
                    .map(|(t, d)| (t, std::ptr::from_ref(d)))
                    .eq(parts
                        .plan
                        .uses
                        .iter()
                        .map(|(t, d)| (t, std::ptr::from_ref(d)))))
        {
            return Html {
                content: Content::Mixed(text, parts),
                file: "",
            };
        }
        Html::__using(
            text,
            if uses.is_empty() {
                parent.uses.clone()
            } else {
                uses
            },
        )
    }

    fn compose(
        &self,
        parent: &'static SegmentPlan,
        ends: [usize; 4],
        text: &str,
    ) -> Option<Segments> {
        let children = self.0.map(|c| c.map(|s| s.plan));
        let mut offsets = [0; 4];
        let mut count = 0;
        let mut start: usize = 0;
        for (index, run) in parent.runs[..parent.runs.len() - 1].iter().enumerate() {
            start = start.checked_add(run.markup.as_str().len())?;
            if let Some(child) = self.0[index] {
                for end in &child.ends[..child.plan.runs.len() - 1] {
                    *offsets.get_mut(count)? = start.checked_add(usize::from(*end))?;
                    count += 1;
                }
            } else {
                *offsets.get_mut(count)? = ends[index];
                count += 1;
            }
            start = ends[index];
        }
        let cached = parent.composed.get_or_init(|| {
            let mut runs = Vec::with_capacity(count + 1);
            let mut attributes = parent.attributes;
            let mut current = parent.runs[0].markup.clone();
            for (index, next) in parent.runs[1..].iter().enumerate() {
                if let Some(child) = children[index] {
                    attributes |= child.attributes;
                    let (first, rest) = child.runs.split_first().unwrap();
                    runs.push(Html::concat([current, first.markup.clone()]));
                    let (last, middle) = rest.split_last().unwrap();
                    runs.extend(middle.iter().map(|r| r.markup.clone()));
                    current = Html::concat([last.markup.clone(), next.markup.clone()]);
                } else {
                    runs.push(current);
                    current = next.markup.clone();
                }
            }
            runs.push(current);
            Box::new(Composition {
                children,
                plan: SegmentPlan::build(runs.into_iter(), attributes),
            })
        });
        if children
            .iter()
            .zip(&cached.children)
            .all(|(a, b)| match (a, b) {
                (Some(a), Some(b)) => std::ptr::eq(*a, *b),
                (None, None) => true,
                _ => false,
            })
        {
            cached.plan.bind(text, offsets)
        } else {
            None
        }
    }
}

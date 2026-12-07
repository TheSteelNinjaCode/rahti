//! The refusals `html!` words, which live beside the template parser in
//! `rahti-js`, and the one that needs this crate's own types.

pub use rahti_js::authoring::*;

/// `project.nmae` when `project` comes from a server value and the struct
/// that value is made of has no such field: the message, the label on the
/// field, and a note. The compiler reports these, and shows in place of
/// `{Self}` the object that lacks the field: a marker whose name is the
/// struct's followed by its fields.
pub fn server_value_field(
    owner: &str,
    field: &str,
    from: &crate::state_types::From,
    line: &str,
) -> [String; 3] {
    use crate::state_types::From;
    let label = "`{Self}` names the struct this is, then its fields".to_string();
    let serde = "The fields are the JSON Serde writes, not the Rust spelling.";
    match from {
        From::Constant(value) => [
            format!(
                "rahti[RAHTI_SERVER_VALUE_FIELD]: `{owner}` has no field `{field}`{line}: it \
                 comes from the server value `{value}`, whose Rust struct has no such field"
            ),
            label,
            format!(
                "{serde} To read a field the struct does not have, add it to the struct \
                 `{value}` is rendered from. run: cargo rahti explain RAHTI_SERVER_VALUE_FIELD"
            ),
        ],
        From::State(state) => [
            format!(
                "rahti[RAHTI_STATE_FIELD]: `{owner}` has no field `{field}`{line}: the state \
                 `{state}` only ever holds the server value it starts from, whose Rust struct \
                 has no such field"
            ),
            label,
            format!(
                "{serde} To keep other fields in `{state}`, give it a value built in the \
                 script, as in `rows.map((row) => ({{ ...row, open: false }}))`, and it is no \
                 longer checked. run: cargo rahti explain RAHTI_STATE_FIELD"
            ),
        ],
        From::SeededState(state, rpc) => [
            format!(
                "rahti[RAHTI_STATE_FIELD]: `{owner}` has no field `{field}`{line}: the state \
                 `{state}` holds the server value it starts from or what `{rpc}` answers, and \
                 neither has such a field"
            ),
            label,
            format!(
                "{serde} See that rpc's `response` in `.rahti/manifest.json`. To keep other \
                 fields in `{state}`, give it a value built in the script, as in \
                 `rows.map((row) => ({{ ...row, open: false }}))`, and it is no longer checked. run: cargo rahti explain RAHTI_STATE_FIELD"
            ),
        ],
    }
}

/// A field read off a server value whose struct is private to its file: the
/// warning's note. The check that refuses a missing field is generated
/// beside the routes, where a private struct cannot be named, so the read
/// goes unchecked.
pub fn private_server_value(owner: &str, name: &str, line: &str) -> String {
    format!(
        "rahti[RAHTI_PRIVATE_SERVER_VALUE]: the fields read off `{owner}`{line} are not checked: \
         its server value is a `{name}`, a struct private to this file, which the checks \
         generated beside the routes cannot name. Write `pub(crate) struct {name}` (or `pub`). run: cargo rahti explain RAHTI_PRIVATE_SERVER_VALUE"
    )
}

//! Checking what a component's tag hands it as client code.
//!
//! Which props a tag passes is the compiler's to check: each is a field of
//! the component's props struct, and `#[component]` lists the ones a tag has
//! to pass. What is left here is a prop whose value can never be the
//! function or value it is meant to be.

use rahti_js::Code;

use crate::parse::{ClientKind, ClientSource, Error};

/// A `{…}` prop on a client tag whose whole value is a call that can never
/// give a function: a setter of the template's own `pp.state`, in any prop,
/// or, in a callback prop (`on-…`), a function the template's script
/// declares that returns no value. Anything else a call may return is left
/// alone: `on-close={closer(id)}` may well return the callback.
pub fn check_calls(sources: &[ClientSource]) -> Result<(), Error> {
    let Some(script) = sources
        .iter()
        .find(|source| source.kind == ClientKind::Script)
    else {
        return Ok(());
    };
    for source in sources {
        let (Some(component), Some(attribute), ClientKind::Expression) =
            (&source.component, &source.attribute, source.kind)
        else {
            continue;
        };
        let Some(callee) = rahti_js::called_name(&source.source) else {
            continue;
        };
        let setter = rahti_js::state_uses(Code::Script, &script.source)
            .states
            .iter()
            .any(|state| state.setter.as_deref() == Some(callee.as_str()));
        let callback = attribute.to_ascii_lowercase().starts_with("on-");
        let returns_nothing =
            callback && rahti_js::functions_returning_nothing(&script.source).contains(&callee);
        if setter || returns_nothing {
            return Err(Error {
                span: source.span,
                msg: crate::authoring::prop_called(
                    component,
                    attribute,
                    source.source.trim(),
                    &callee,
                    setter,
                ),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/props.rs"]
mod tests;

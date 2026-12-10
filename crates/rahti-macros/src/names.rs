//! The names a block's client code reads that nothing can supply: the
//! check itself lives in `rahti-js`, where the development tools run it on
//! an edited template without the compiler, and this is where `html!`
//! reports what it finds on the token that wrote it.

pub use rahti_js::scope::*;

use crate::parse::{ClientSource, Error};

/// Refuses the first name the block's code reads that nothing supplies.
///
/// `sources` is the template's own code followed by the code of the
/// script-less templates written inline in its markup
/// (`Parsed::nested_code`), which reads this block's scope as the
/// template's own does.
pub fn check(sources: &[ClientSource]) -> Result<(), Error> {
    let Some(unknown) = unknown(sources).into_iter().next() else {
        return Ok(());
    };
    let locator = crate::rpc_calls::Locator::new(&sources[unknown.source]);
    Err(Error {
        span: locator.span(&unknown.span),
        msg: crate::authoring::unknown_name(
            unknown.place,
            &unknown.name,
            &unknown.known,
            &locator.line_at(unknown.span.start),
        ),
    })
}

#[cfg(test)]
#[path = "tests/names.rs"]
mod tests;

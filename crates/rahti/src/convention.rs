//! What the generated router asks of the functions a convention file
//! declares, said in the application's terms when one does not fit.
//!
//! The router hands `page` and the methods of a `route.rs` to axum, whose
//! own error for a function it cannot call names neither the file nor the
//! convention. These make the same method router axum's own functions make,
//! once, while the router is built, and exist for the message a wrong
//! function gets: the convention, and on the line the compiler shows, the
//! file the function is in.

use std::future::Future;

use axum::handler::Handler;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect};
use axum::routing::{MethodFilter, MethodRouter};

/// A return type a `page` function may hand back to the router.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be returned from a `page` function",
    label = "a `page` returns `Html`, `Page<Html>`, `Redirect`, or a `rahti::Result` of one",
    note = "return `Html` (from `html! {{ … }}`), `Page::new(html! {{ … }}, metadata)`, `(StatusCode, Html)`, `Redirect`, or `rahti::Result<…>`",
    note = "for raw text, JSON, or custom responses, use a `route.rs` API endpoint instead of `page.rs`",
    note = "run: cargo rahti explain RAHTI_PAGE_FORM"
)]
pub trait PageReturn: IntoResponse {}

impl PageReturn for crate::Html {}
impl PageReturn for crate::Page<crate::Html> {}
impl PageReturn for Redirect {}
impl PageReturn for (StatusCode, crate::Html) {}
impl PageReturn for (StatusCode, crate::Page<crate::Html>) {}
impl<T: PageReturn> PageReturn for crate::Result<T> {}

/// A `page` function the router can serve.
#[diagnostic::on_unimplemented(
    message = "this `page` function cannot serve its route",
    label = "the `page` of the file named on this line",
    note = "a page is `pub async fn page(…) -> Html`; it may also return `Page<Html>`, `(StatusCode, Html)`, `Redirect`, or a `rahti::Result` of one",
    note = "each parameter is an extractor, as in `Path(id): Path<i32>` for a `[id]` segment or `Query(filter): Query<Filter>`; a plain `id: i32` is not one",
    note = "everything held across an `.await` is `Send`: no `Rc`, `RefCell` borrow or lock guard",
    note = "`src/routes.rs` is generated, so the fix is in the page's own file",
    note = "run: cargo rahti explain RAHTI_PAGE_FORM"
)]
pub trait PageFunction<T>: Handler<T, ()> {}

macro_rules! impl_page_function {
    ($($ty:ident),*) => {
        impl<F, Fut, Res, M, $($ty,)*> PageFunction<(M, $($ty,)*)> for F
        where
            F: FnOnce($($ty,)*) -> Fut + Handler<(M, $($ty,)*), ()>,
            Fut: Future<Output = Res> + Send,
            Res: PageReturn,
        {}
    };
}

impl_page_function!();
impl_page_function!(T1);
impl_page_function!(T1, T2);
impl_page_function!(T1, T2, T3);
impl_page_function!(T1, T2, T3, T4);
impl_page_function!(T1, T2, T3, T4, T5);
impl_page_function!(T1, T2, T3, T4, T5, T6);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13);
impl_page_function!(T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14);
impl_page_function!(
    T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14, T15
);
impl_page_function!(
    T1, T2, T3, T4, T5, T6, T7, T8, T9, T10, T11, T12, T13, T14, T15, T16
);

/// A `layout` function the router can wrap a page with.
#[diagnostic::on_unimplemented(
    message = "this `layout` function does not match the `layout.rs` convention",
    label = "must be `pub fn layout(children: Html) -> Html`",
    note = "a layout is synchronous with one argument: `pub fn layout(children: Html) -> Html` (no `async`, no extractors)",
    note = "read request state inside a layout with `rahti::auth::session()` or `rahti::i18n::locale()`",
    note = "`src/routes.rs` is generated, so the fix is in the layout's own file"
)]
pub trait LayoutFunction: FnOnce(crate::Html) -> crate::Html {}
impl<F: FnOnce(crate::Html) -> crate::Html> LayoutFunction for F {}

/// An `error` boundary function the router can render a failure through.
#[diagnostic::on_unimplemented(
    message = "this `error` function does not match the `error.rs` convention",
    label = "must be `pub fn error(info: ErrorInfo) -> Html`",
    note = "an error boundary is synchronous with one argument: `pub fn error(info: ErrorInfo) -> Html` (no `async`, no extractors)",
    note = "`src/routes.rs` is generated, so the fix is in the error boundary's own file"
)]
pub trait ErrorFunction: FnOnce(crate::ErrorInfo) -> crate::Html {}
impl<F: FnOnce(crate::ErrorInfo) -> crate::Html> ErrorFunction for F {}

/// The route of the `page` function declared in `file`.
pub fn page<H, T>(file: &'static str, page: H) -> MethodRouter
where
    H: PageFunction<T>,
    T: 'static,
{
    let router = axum::routing::get(page);
    if file.contains('[') {
        router.layer(axum::middleware::from_fn(capture_params))
    } else {
        router
    }
}

/// JSON for the route description. Only a dynamic page pays for this layer.
#[derive(Clone)]
pub(crate) struct RouteParams(pub(crate) String);

async fn capture_params(
    matched: axum::extract::MatchedPath,
    original: axum::extract::OriginalUri,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let Ok(params) = route_params(matched.as_str(), original.path()) else {
        return (StatusCode::BAD_REQUEST, "Invalid UTF-8 in route parameter").into_response();
    };
    let mut response = next.run(request).await;
    if let Some(params) = params {
        response.extensions_mut().insert(params);
    }
    response
}

// Follow axum's matched pattern. Split before decoding so a literal %2F
// stays inside its segment, including in a catch-all.
fn route_params(pattern: &str, path: &str) -> Result<Option<RouteParams>, std::str::Utf8Error> {
    fn decode(raw: &str) -> Result<String, std::str::Utf8Error> {
        percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .map(|s| s.into_owned())
    }
    let mut params = serde_json::Map::new();
    let mut segments = path.split('/');
    for segment in pattern.split('/') {
        let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
            segments.next();
            continue;
        };
        if let Some(key) = name.strip_prefix('*') {
            let tail = segments.map(decode).collect::<Result<Vec<_>, _>>()?;
            params.insert(key.to_owned(), tail.into());
            break;
        }
        if let Some(value) = segments.next() {
            params.insert(name.to_owned(), decode(value)?.into());
        }
    }
    Ok((!params.is_empty()).then(|| {
        let json = serde_json::Value::Object(params).to_string();
        RouteParams(json.replace('<', r"\u003c"))
    }))
}

/// A method function of a `route.rs` the router can serve.
#[diagnostic::on_unimplemented(
    message = "this `route.rs` function cannot serve its method",
    label = "the function of the file named on this line",
    note = "an API method is `pub async fn get(…)`, `post`, `put`, `patch` or `delete`, returning anything that is a response: a `String`, `Json<T>`, a `(StatusCode, Json<T>)`, or a `rahti::Result` of one",
    note = "each parameter is an extractor, as in `Path(id): Path<i32>` or `Json(input): Json<Input>`, and the one that reads the body comes last",
    note = "everything held across an `.await` is `Send`: no `Rc`, `RefCell` borrow or lock guard",
    note = "`src/routes.rs` is generated, so the fix is in the route's own file",
    note = "run: cargo rahti explain RAHTI_ROUTE_FORM"
)]
pub trait RouteFunction<T>: Handler<T, ()> {}
impl<H, T> RouteFunction<T> for H where H: Handler<T, ()> {}

/// The route of one method function of the `route.rs` at `file`.
pub fn route<H, T>(file: &'static str, method: MethodFilter, function: H) -> MethodRouter
where
    H: RouteFunction<T>,
    T: 'static,
{
    let _ = file;
    axum::routing::on(method, function)
}

#[cfg(test)]
#[path = "tests/convention.rs"]
mod tests;

//! What the generated router asks of the functions a convention file
//! declares, said in the application's terms when one does not fit.
//!
//! The router hands `page` and the methods of a `route.rs` to axum, whose
//! own error for a function it cannot call names neither the file nor the
//! convention. These make the same method router axum's own functions make,
//! once, while the router is built, and exist for the message a wrong
//! function gets: the convention, and on the line the compiler shows, the
//! file the function is in.

use axum::handler::Handler;
use axum::routing::{MethodFilter, MethodRouter};

/// A `page` function the router can serve.
#[diagnostic::on_unimplemented(
    message = "this `page` function cannot serve its route",
    label = "the `page` of the file named on this line",
    note = "a page is `pub async fn page(…) -> Html`; it may also return `Page<Html>`, or a `rahti::Result` of either",
    note = "each parameter is an extractor, as in `Path(id): Path<i32>` for a `[id]` segment or `Query(filter): Query<Filter>`; a plain `id: i32` is not one",
    note = "everything held across an `.await` is `Send`: no `Rc`, `RefCell` borrow or lock guard",
    note = "`src/routes.rs` is generated, so the fix is in the page's own file",
    note = "run: cargo rahti explain RAHTI_PAGE_FORM"
)]
pub trait PageFunction<T>: Handler<T, ()> {}
impl<H, T> PageFunction<T> for H where H: Handler<T, ()> {}

/// The route of the `page` function declared in `file`.
pub fn page<H, T>(file: &'static str, page: H) -> MethodRouter
where
    H: PageFunction<T>,
    T: 'static,
{
    let _ = file;
    axum::routing::get(page)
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

//! The framework's request layers, as services that call the rest of the
//! router directly.
//!
//! A layer here is a step that runs [`Around`] what is inside it: it reads
//! the request, hands it on, and finishes the response. The step is given
//! the inner service itself rather than a boxed copy of it, so a request
//! passes a layer for the price of one boxed future, and a layer whose
//! request half finishes without waiting for anything — every one but a
//! session-store lookup and an application's own middleware — never copies
//! what is inside it.
//!
//! The generated router applies its layers as one stack, in a single
//! `Router::layer` call. Axum boxes and copies the remaining chain once per
//! `layer` call on every request, so a stack of six layers applied one call
//! at a time pays for that six times over.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use axum::extract::Request;
use axum::response::Response;
use tower::{Layer, Service};

/// The response a layer answers with, when it is ready.
pub type Answer = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

/// An answer that is ready already: a refusal, or a redirect.
pub(crate) fn answered(response: Response) -> Answer {
    Box::pin(std::future::ready(Ok(response)))
}

/// `future` as an [`Answer`]: itself when it is one already.
///
/// A step that only hands its request on returns what the step inside it
/// answered. That is an [`Answer`] whenever the step inside is one of these,
/// and boxing it again is an allocation for a pointer to a pointer. `F` is
/// known when this is compiled, so asking which it is costs a request
/// nothing.
pub(crate) fn passed<F>(future: F) -> Answer
where
    F: Future<Output = Result<Response, Infallible>> + Send + 'static,
{
    let mut held = Some(future);
    let any: &mut dyn std::any::Any = &mut held;
    if let Some(answer) = any.downcast_mut::<Option<Answer>>().and_then(Option::take) {
        return answer;
    }
    match held {
        Some(future) => Box::pin(future),
        None => unreachable!("only an `Answer` is taken, and it was returned"),
    }
}

/// What a route answers with, the error that cannot happen taken off.
pub(crate) fn infallible(answer: Result<Response, Infallible>) -> Response {
    match answer {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

/// One step around the rest of the router.
///
/// `inner` has been polled ready, so a step whose request half is finished
/// when it returns calls it there and then; a step that has to wait first
/// takes a copy of it into its answer.
pub trait Around: Clone + Send + Sync + 'static {
    fn around<S>(&self, request: Request, inner: &mut S) -> Answer
    where
        S: Service<Request, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Future: Send + 'static;
}

/// The layer for a step.
#[derive(Clone, Copy, Debug)]
pub struct AroundLayer<A>(pub(crate) A);

impl<A: Around, S> Layer<S> for AroundLayer<A> {
    type Service = AroundService<A, S>;

    fn layer(&self, inner: S) -> Self::Service {
        AroundService {
            step: self.0.clone(),
            inner,
        }
    }
}

/// A step and what it runs around.
#[derive(Clone, Copy, Debug)]
pub struct AroundService<A, S> {
    step: A,
    inner: S,
}

impl<A, S> Service<Request> for AroundService<A, S>
where
    A: Around,
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + Sync + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Answer;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Answer {
        self.step.around(request, &mut self.inner)
    }
}

#[cfg(test)]
#[path = "tests/middleware.rs"]
mod tests;

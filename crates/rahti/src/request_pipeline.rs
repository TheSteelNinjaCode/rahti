//! Ordered application middleware for matched dynamic requests.
//!
//! Rahti's generated router places this chain inside authentication and
//! outside handlers, layouts, page caching, and RPC dispatch. Framework-owned
//! CSRF, rate limiting, and security-header layers remain outside it.

use std::any::Any;
use std::convert::Infallible;
use std::fmt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use axum::extract::Request;
use axum::http::Method;
use axum::response::Response;
use futures_util::FutureExt;
use tower::Service;

use crate::middleware::{Answer, Around, AroundLayer, infallible};

type ResponseFuture = Pin<Box<dyn Future<Output = Response> + Send + 'static>>;
type Step = dyn Fn(Request, Next) -> ResponseFuture + Send + Sync + 'static;
/// What lies past the last step: the route, its layouts and its handler.
type Terminal = Box<dyn FnOnce(Request) -> ResponseFuture + Send + Sync + 'static>;

/// An ordered chain of application-defined request middleware.
///
/// Steps run in registration order on the way to the handler and unwind in
/// reverse order on the response. A step may return a response without
/// calling [`Next::run`] to stop dispatch deliberately.
#[derive(Clone, Default)]
pub struct RequestPipeline {
    steps: Arc<[Arc<Step>]>,
}

impl RequestPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append one asynchronous middleware function.
    pub fn with<F, Fut>(self, middleware: F) -> Self
    where
        F: Fn(Request, Next) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let mut steps = self.steps.iter().cloned().collect::<Vec<_>>();
        steps.push(Arc::new(move |request, next| {
            Box::pin(middleware(request, next))
        }));
        Self {
            steps: steps.into(),
        }
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

impl fmt::Debug for RequestPipeline {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestPipeline")
            .field("steps", &self.steps.len())
            .finish()
    }
}

/// The remainder of the application chain.
///
/// Pass the request to [`run`](Self::run) exactly once. Middleware owns the
/// request while it runs, so it can change headers and extensions before
/// continuing, then inspect or change the returned response.
pub struct Next {
    steps: Arc<[Arc<Step>]>,
    index: usize,
    terminal: Option<Terminal>,
}

impl Next {
    pub async fn run(mut self, request: Request) -> Response {
        if let Some(step) = self.steps.get(self.index).cloned() {
            self.index += 1;
            return step(request, self).await;
        }

        let terminal = self
            .terminal
            .take()
            .expect("rahti: request-pipeline next called after the terminal handler");
        terminal(request).await
    }
}

impl fmt::Debug for Next {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Next")
            .field("remaining", &self.steps.len().saturating_sub(self.index))
            .finish_non_exhaustive()
    }
}

fn installed() -> &'static RwLock<RequestPipeline> {
    static INSTALLED: OnceLock<RwLock<RequestPipeline>> = OnceLock::new();
    INSTALLED.get_or_init(|| RwLock::new(RequestPipeline::new()))
}

/// Install the complete application pipeline.
///
/// Build the generated router only after this call. Each router snapshots the
/// installed chain, so replacing it later does not mutate an already-running
/// application.
pub fn configure(pipeline: RequestPipeline) {
    match installed().write() {
        Ok(mut current) => *current = pipeline,
        Err(poisoned) => *poisoned.into_inner() = pipeline,
    }
}

/// Snapshot the installed chain for a generated dynamic-route group.
#[doc(hidden)]
pub fn state() -> RequestPipeline {
    installed()
        .read()
        .map(|pipeline| pipeline.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

/// The generated layer for a dynamic-route group.
#[doc(hidden)]
pub fn layer(pipeline: RequestPipeline) -> AroundLayer<RequestPipeline> {
    AroundLayer(pipeline)
}

impl Around for RequestPipeline {
    fn around<S>(&self, request: Request, inner: &mut S) -> Answer
    where
        S: Service<Request, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Future: Send + 'static,
    {
        let rpc = request.headers().contains_key("x-pp-function");

        // No application middleware, which is most applications: the route
        // is called directly, and only its panic is caught here.
        if self.steps.is_empty() {
            let response = inner.call(request);
            return Box::pin(async move {
                Ok(match AssertUnwindSafe(response).catch_unwind().await {
                    Ok(response) => infallible(response),
                    Err(panic) => panicked(panic, rpc),
                })
            });
        }

        // The last step decides when the route runs, so a copy of it waits
        // behind the chain.
        let mut route = inner.clone();
        // While developing, whether a page's request reached its route.
        let watched =
            (!rpc && request.method() == Method::GET && crate::dev::recording()).then(|| {
                (
                    request.uri().path().to_string(),
                    Arc::<AtomicBool>::default(),
                )
            });
        let reached = watched.as_ref().map(|(_, reached)| reached.clone());
        let dispatch = Next {
            steps: self.steps.clone(),
            index: 0,
            terminal: Some(Box::new(move |request| {
                if let Some(reached) = reached {
                    reached.store(true, Ordering::Relaxed);
                }
                Box::pin(route.call(request).map(infallible))
            })),
        }
        .run(request);
        Box::pin(async move {
            Ok(match AssertUnwindSafe(dispatch).catch_unwind().await {
                Ok(response) => {
                    if let Some((path, reached)) = watched
                        && !reached.load(Ordering::Relaxed)
                    {
                        crate::dev::record_answered(&path, response.status());
                    }
                    response
                }
                Err(panic) => panicked(panic, rpc),
            })
        })
    }
}

fn panicked(panic: Box<dyn Any + Send + 'static>, rpc: bool) -> Response {
    if rpc {
        crate::rpc_panic_response(panic)
    } else {
        crate::panic_response(panic)
    }
}

#[cfg(test)]
#[path = "tests/request_pipeline.rs"]
mod tests;

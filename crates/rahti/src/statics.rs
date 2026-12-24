//! Serving `public/`.

use std::convert::Infallible;
use std::path::PathBuf;
use std::task::{Context, Poll};

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::future::BoxFuture;
use tower::{Service, ServiceExt};

use crate::error::{problem_response, wants_problem};
use crate::rate_limit::PublicPath;

#[cfg(test)]
#[path = "tests/statics.rs"]
mod tests;

/// Environment override for the asset root.
///
/// `ServeDir` resolves relative paths against the process working directory,
/// not the binary, so a release copied anywhere but the crate root would 404
/// on every asset without this.
pub const PUBLIC_DIR_ENV: &str = "RAHTI_PUBLIC_DIR";

/// Where static files live, `default` coming from `rahti.config.json`.
pub fn public_dir(default: &str) -> PathBuf {
    std::env::var_os(PUBLIC_DIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default))
}

/// The generated router's fallback: the public directory, and `missing`
/// for a path it does not hold.
///
/// The file server does each step on the blocking thread pool, and on
/// Windows a 404 cost it several round trips there. A GET or HEAD for a path
/// the observability layer already found missing goes to `missing` at once;
/// every other request is the file server's, as `files` is configured.
pub fn public_files<S, F>(files: S, missing: F) -> PublicFiles<S, F> {
    PublicFiles { files, missing }
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct PublicFiles<S, F> {
    files: S,
    missing: F,
}

impl<S, F> Service<Request> for PublicFiles<S, F>
where
    S: Service<Request, Error = Infallible> + Clone + Send + 'static,
    S::Response: IntoResponse,
    S::Future: Send + 'static,
    F: Service<Request, Error = Infallible> + Clone + Send + 'static,
    F::Response: IntoResponse,
    F::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = BoxFuture<'static, Result<Response, Infallible>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Each call drives a clone of the service it picks to readiness.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        // Nothing here answers a method but these two, so an API client is
        // told so without asking the file server.
        let problem = wants_problem(request.headers());
        if problem && !matches!(request.method(), &Method::GET | &Method::HEAD) {
            return Box::pin(async { Ok(no_route()) });
        }
        let missing = matches!(request.method(), &Method::GET | &Method::HEAD)
            && request.extensions().get::<PublicPath>() == Some(&PublicPath::Missing);
        if missing {
            let service = self.missing.clone();
            Box::pin(async move { Ok(answer(service.oneshot(request).await, problem)) })
        } else {
            let service = self.files.clone();
            Box::pin(async move { Ok(answer(service.oneshot(request).await, problem)) })
        }
    }
}

/// What the service answered, its 404 page replaced for a client that asked
/// for JSON. Anything else it says, such as the auth guard's redirect, stands.
fn answer<R: IntoResponse>(result: Result<R, Infallible>, problem: bool) -> Response {
    let response = match result {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    };
    if problem && response.status() == StatusCode::NOT_FOUND {
        return no_route();
    }
    response
}

fn no_route() -> Response {
    problem_response(StatusCode::NOT_FOUND, "No route answers this path.".into())
}

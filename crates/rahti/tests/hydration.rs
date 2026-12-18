//! Full document and subsequent navigation through the actual client module.
#![cfg(feature = "browser-test")]

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    middleware::map_response,
    routing::get,
};
use rahti::{
    Html,
    browser::{Browser, serve},
    component, html,
};
use tower::ServiceExt;

#[component]
fn Stepper(start: usize) -> Html {
    html! {
        <button type="button" onclick={setCount(count + 1)}>
            "Count " {count}
            <script>r##"const [count, setCount] = pp.state(pp.props.start);"##</script>
        </button>
    }
}

fn shell(children: Html) -> Html {
    html! {
        <html>
            <head><script type="module" src="/boot.js"></script></head>
            <body><header>"Header"</header>@{children}</body>
        </html>
    }
    .__route("layout")
}

fn page(name: &str) -> Html {
    html! {
        <main>
            <h1>@{name}</h1>
            <Stepper start=@{3usize} />
            <Stepper start=@{7usize} />
            <a href="/next">"Next"</a>
        </main>
    }
    .__route("page")
}

#[component]
fn Greeting(name: String) -> Html {
    html! { <h1>"Hello " @{name}</h1> }
}

#[component]
fn Later() -> Html {
    html! {
        <button type="button" onclick={setCount(count + 1)}>
            "Later " {count}
            <script>r##"const [count, setCount] = pp.state(0);"##</script>
        </button>
    }
}

#[component]
fn Profile(name: String) -> Html {
    html! {
        <article>
            <Greeting name=@{name} />
            <p>"This profile has a fixed introduction shared by all visitors and a personalized greeting."</p>
            <a href="/other">"Another profile"</a>
            <section data-rahti-hydrate="visible" style="margin-top: 9000px">
                <Later />
            </section>
        </article>
    }
}

fn fixed() -> Html {
    html! {
        <main>
            <h1>"Fixed content"</h1>
            <p>"This complete introduction is shared across visits. The browser can keep the markup and let each mounted counter create its own independent state."</p>
            <Later />
        </main>
    }.__route("page")
}

fn nested(name: &str) -> Html {
    html! { <main><Profile name=@{name.to_owned()} /></main> }.__route("page")
}

#[tokio::test(flavor = "multi_thread")]
async fn cached_definitions_mount_and_hydrate_once_per_instance() {
    let public = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public");
    rahti::install_assets(&public);
    let client = rahti::asset(rahti::client::PATH);
    let versioned = client != rahti::client::PATH;
    let main = format!(
        r#"import "/pp.js";
        import "{client}";
        window.firstButton = document.querySelector("x-stepper button");
        window.firstHeader = document.querySelector("header");
        globalThis.pp.mount();"#
    );
    let js = |source: String| {
        (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            source,
        )
    };
    let bundle = std::fs::read_to_string(public.join("js/pp-reactive-v2.min.js")).unwrap();
    let app = Router::new()
        .route("/", get(|| async { page("Ada") }))
        .route("/fixed", get(|| async { fixed() }))
        .route("/nested", get(|| async { nested("Jo 🦀") }))
        .route("/other", get(|| async { nested("Lin & Kai") }))
        .route("/next", get(|| async { page("Lin") }))
        .layer(map_response(|res| rahti::apply_root_layout(shell, res)))
        .route("/boot.js", get(move || async move { js(main) }))
        .route("/pp.js", get(move || async move { js(bundle) }))
        .merge(rahti::asset_routes(public.clone()))
        .merge(rahti::client::routes())
        .layer(rahti::security_headers())
        .layer(rahti::observability::layer(rahti::observability::state(
            "test", public,
        )));
    if versioned {
        let response = app
            .clone()
            .oneshot(Request::get(client.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
    }
    for nav in [false, true] {
        let request = Request::get(if nav { "/next" } else { "/" })
            .header("X-PP-Navigation", nav.to_string())
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let body = String::from_utf8(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert_eq!(body.contains(" pp-ssr><button"), !nav, "{body}");
        let raw = body
            .split_once(" pp-app>")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let data: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert!(
            data["components"]["page"]["template"]
                .as_str()
                .unwrap()
                .contains(if nav { "Lin" } else { "Ada" })
        );
        let key = data["components"]["page"]["imports"]["x-stepper"]
            .as_str()
            .unwrap();
        assert_eq!(data["components"].get(key).is_none(), versioned);
        if versioned {
            let module = rahti::client::module();
            assert_eq!(data["registry"], module.etag.trim_matches('"'));
            assert!(module.source.contains(key));
            assert!(!module.source.contains("Ada"));
        }
    }
    if versioned && !cfg!(debug_assertions) {
        let fetch = |path: &str, id: &str| {
            let service = app.clone();
            let request = Request::get(path)
                .header("X-PP-Navigation", "true")
                .header("X-PP-Plans", id)
                .body(Body::empty())
                .unwrap();
            let valid = id.len() == 32;
            async move {
                let response = service.oneshot(request).await.unwrap();
                if valid {
                    assert!(
                        response
                            .headers()
                            .get_all(header::CACHE_CONTROL)
                            .iter()
                            .any(|value| value == "private, no-store")
                    );
                }
                let raw = to_bytes(response.into_body(), usize::MAX).await.unwrap();
                let doc = std::str::from_utf8(&raw).unwrap();
                let json = doc
                    .split_once(" pp-app>")
                    .unwrap()
                    .1
                    .split_once("</script>")
                    .unwrap()
                    .0;
                let data: serde_json::Value = serde_json::from_str(json).unwrap();
                (data["components"]["page"].clone(), raw.len())
            }
        };
        let (full, before) = fetch("/other", "00000000000000000000000000000000").await;
        let id = full["plan"][0].as_str().expect("nested plan");
        let (delta, after) = fetch("/other", id).await;
        assert!(delta.get("template").is_none());
        assert_eq!(delta["values"], serde_json::json!(["Lin &amp; Kai"]));
        assert_eq!(delta["imports"], full["imports"]);
        assert!(after < before);
        assert_eq!(fetch("/other", "bad").await.0, full);
        let (fixed_full, _) = fetch("/fixed", id).await;
        let fixed_id = fixed_full["plan"][0].as_str().unwrap();
        let fixed_delta = fetch("/fixed", fixed_id).await.0;
        assert!(fixed_delta.get("template").is_none());
        assert_eq!(fixed_delta["values"], serde_json::json!([]));
        assert_eq!(fixed_delta["imports"], fixed_full["imports"]);
        println!("Nested navigation: {before} to {after} bytes");
    }
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.unwrap() else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();
    browser
        .wait_for("document.querySelector('x-stepper button')?.textContent === 'Count 3'")
        .await
        .unwrap();
    assert!(browser.eval::<bool>("window.firstButton === document.querySelector('x-stepper button') && window.firstHeader === document.querySelector('header')").await.unwrap());
    browser.click("x-stepper button").await.unwrap();
    browser.wait_for("window.firstButton.textContent === 'Count 4' && document.querySelectorAll('x-stepper button')[1].textContent === 'Count 7'").await.unwrap();
    assert!(
        browser
            .eval::<bool>("window.beforeNavigation = true")
            .await
            .unwrap()
    );
    browser.click("a").await.unwrap();
    browser.wait_for("document.querySelector('h1')?.textContent === 'Lin' && window.beforeNavigation && document.querySelector('header') === window.firstHeader").await.unwrap();
    browser
        .wait_for("document.querySelector('x-stepper button')?.textContent === 'Count 3'")
        .await
        .unwrap();

    browser
        .goto(&format!("http://{addr}/nested"))
        .await
        .unwrap();
    browser
        .wait_for(
            "document.querySelector('x-later button') && document.querySelector('pulse-route-0')",
        )
        .await
        .unwrap();
    assert!(
        browser
            .eval::<bool>("document.querySelector('x-later button').textContent.trim() === 'Later'")
            .await
            .unwrap()
    );
    browser
        .eval::<bool>("(document.querySelector('x-later button').scrollIntoView(), true)")
        .await
        .unwrap();
    browser
        .wait_for("document.querySelector('x-later button').textContent === 'Later 0'")
        .await
        .unwrap();
    browser.click("x-later button").await.unwrap();
    browser
        .wait_for("document.querySelector('x-later button').textContent === 'Later 1'")
        .await
        .unwrap();
    browser.eval::<bool>(r#"(() => {
        window.sameDocument = true;
        const send = window.fetch;
        window.fetch = async (...args) => {
            const response = await send(...args);
            if (response.url.endsWith('/other')) {
                window.deltaSeen = (await response.clone().text()).includes('"values":["Lin &amp; Kai"]');
            }
            return response;
        };
        return true;
    })()"#).await.unwrap();
    browser.click("a").await.unwrap();
    browser.wait_for("window.sameDocument && document.querySelector('h1')?.textContent === 'Hello Lin & Kai' && document.querySelector('header') === window.firstHeader").await.unwrap();
    if versioned && !cfg!(debug_assertions) {
        assert!(
            browser
                .eval::<bool>("window.deltaSeen === true")
                .await
                .unwrap()
        );
    }
}

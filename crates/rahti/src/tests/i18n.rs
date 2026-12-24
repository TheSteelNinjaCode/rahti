use super::*;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use http_body_util::BodyExt;
use tower::ServiceExt;

static RESOURCES: &[ResourceSource] = &[
    ResourceSource {
        locale: "en",
        source: "hello = Hello, { $name }\nitems = { $count ->\n [one] One item\n*[other] { $count } items\n}",
    },
    ResourceSource {
        locale: "es",
        source: "hello = Hola, { $name }",
    },
];
static FALLBACKS: &[FallbackSource] = &[FallbackSource {
    locale: "es",
    fallbacks: &["en"],
}];

fn router() -> Router {
    let state = state("en", &["en", "es"], FALLBACKS, RESOURCES);
    Router::new()
        .route(
            "/{locale}",
            get(|| async {
                format!(
                    "{}|{}|{}|{}",
                    locale().as_str(),
                    t_with("hello", &[("name", "Ada".into())]),
                    t_with("items", &[("count", 2.into())]),
                    localized_path("/account")
                )
            }),
        )
        .route("/plain", get(|| async { locale().0 }))
        .layer(axum::middleware::from_fn_with_state(state, middleware))
}

#[tokio::test]
async fn an_unprefixed_route_negotiates_accept_language() {
    let response = router()
        .oneshot(
            Request::get("/plain")
                .header(header::ACCEPT_LANGUAGE, "fr;q=0.9, es;q=0.8")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "es");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(String::from_utf8(body.to_vec()).unwrap(), "es");
}

#[tokio::test]
async fn route_locale_selects_catalog_and_falls_back() {
    let response = router()
        .oneshot(Request::get("/es").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "es");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(
        body,
        "es|Hola, \u{2068}Ada\u{2069}|\u{2068}2\u{2069} items|/es/account"
    );
}

#[tokio::test]
async fn unsupported_route_locale_is_not_found() {
    let response = router()
        .oneshot(Request::get("/fr").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[test]
fn direction_uses_the_language_subtag() {
    assert_eq!(direction_for("ar-EG"), "rtl");
    assert_eq!(direction_for("en-US"), "ltr");
}

#[test]
fn only_an_explicit_locale_is_safe_for_page_caching() {
    let mut request = Request::get("/").body(Body::empty()).unwrap();
    assert!(request_cache_safe(&request));
    request
        .extensions_mut()
        .insert(LocaleSelection { explicit: false });
    assert!(!request_cache_safe(&request));
    request
        .extensions_mut()
        .insert(LocaleSelection { explicit: true });
    assert!(request_cache_safe(&request));
}

/// Route policies are written without a locale, so the prefix a localized
/// request carries is taken off before they are matched — and only a whole
/// first segment is a prefix.
#[tokio::test]
async fn the_policy_path_is_the_route_without_its_locale() {
    let state = state("en", &["en", "es"], FALLBACKS, RESOURCES);
    let scoped = |locale: &str, explicit: bool| Context {
        state: state.clone(),
        locale: locale.to_string(),
        explicit,
    };

    CURRENT
        .scope(scoped("es", true), async {
            assert_eq!(policy_path("/es"), "/");
            assert_eq!(policy_path("/es/account"), "/account");
            assert_eq!(policy_path("/es/"), "/");
            // The router takes a locale however it is spelled, so the policy
            // reads the same route.
            assert_eq!(policy_path("/ES/account"), "/account");
            assert_eq!(policy_path("/ES"), "/");
            assert_eq!(policy_path("/escape"), "/escape");
            assert_eq!(policy_path("/account"), "/account");
            assert_eq!(policy_path("/"), "/");
        })
        .await;
    // A negotiated locale is not in the URL, so there is nothing to take off.
    CURRENT
        .scope(scoped("es", false), async {
            assert_eq!(policy_path("/es/account"), "/es/account");
        })
        .await;
    // Outside a localized request the path is the route.
    assert_eq!(policy_path("/es/account"), "/es/account");
}

/// On a request that negotiated its locale, a configured target is localized
/// exactly when no route serves it as written and one serves its localized
/// form. `/signin` beside a `/{locale}` home is not that route: the segment
/// takes only a locale.
#[tokio::test]
async fn a_negotiated_target_is_localized_when_only_its_localized_form_is_a_route() {
    static ROUTES: &[&str] = &[
        "/",
        "/{locale}",
        "/{locale}/signin",
        "/{locale}/files/{*rest}",
        "/plain",
        "/teams/{id}",
    ];
    let state = state("en", &["en", "es"], FALLBACKS, RESOURCES);
    state.serves(ROUTES);
    let app = Router::new()
        .route(
            "/plain",
            get(|| async {
                [
                    "/signin",
                    "/signin?next=%2Fplain",
                    "/plain",
                    "/",
                    "/teams/3",
                    "/files/a/b",
                    "/nowhere",
                    "/es/signin",
                ]
                .map(scoped_path)
                .join(" ")
            }),
        )
        .layer(axum::middleware::from_fn_with_state(state, middleware));
    let response = app
        .oneshot(
            Request::get("/plain")
                .header(header::ACCEPT_LANGUAGE, "es")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "/es/signin /es/signin?next=%2Fplain /plain / /teams/3 /es/files/a/b /nowhere /es/signin"
    );
}

/// Every configured locale in order, then the default for any other reader,
/// whichever locale the path was written with.
#[tokio::test]
async fn alternates_name_the_page_in_every_locale() {
    let state = state("en", &["en", "es"], FALLBACKS, RESOURCES);
    let app = Router::new()
        .route(
            "/{locale}/about",
            get(|| async {
                let paths = |path: &str| {
                    alternates(path)
                        .into_iter()
                        .map(|(tag, url)| {
                            let path = url.find("/e").map_or("", |at| &url[at..]).to_string();
                            format!("{tag}={path}")
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                assert_eq!(paths("/about"), paths("/es/about"));
                assert_eq!(paths("/"), "en=/en es=/es x-default=/en");
                assert_eq!(paths("/es"), paths("/"));
                paths("/about")
            }),
        )
        .layer(axum::middleware::from_fn_with_state(state, middleware));
    let response = app
        .oneshot(Request::get("/es/about").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        String::from_utf8(body.to_vec()).unwrap(),
        "en=/en/about es=/es/about x-default=/en/about"
    );
}

/// `NUMBER` writes a number as the message's locale does, still picks its
/// plural form, and leaves a number written without it as it was.
#[test]
fn number_writes_a_number_as_the_locale_does() {
    const SOURCE: &str = "plain = { $n }\nnumber = { NUMBER($n) }\n\
        price = { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2) }\n\
        year = { NUMBER($n, useGrouping: \"false\") }\n\
        code = { NUMBER($n, minimumIntegerDigits: 3) }\n\
        items = { NUMBER($n) ->\n [one] { NUMBER($n) } item\n*[other] { NUMBER($n) } items\n}\n\
        place = { NUMBER($n, type: \"ordinal\") ->\n [one] { $n }st\n [two] { $n }nd\n*[other] { $n }th\n}";
    let said = |locale: &str, key: &str, value: Argument| {
        let bundle = bundle(locale, &[SOURCE]);
        let mut args = FluentArgs::new();
        match value {
            Argument::String(text) => args.set("n", text),
            Argument::Number(number) => args.set("n", FluentValue::from(number)),
        }
        let mut errors = Vec::new();
        let pattern = bundle.get_message(key).unwrap().value().unwrap();
        let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        text.replace(['\u{2068}', '\u{2069}'], "")
    };
    for (locale, expected) in [
        ("en", "1,234,567.891"),
        ("de", "1.234.567,891"),
        ("fr", "1\u{202f}234\u{202f}567,891"),
        ("fi", "1\u{a0}234\u{a0}567,891"),
        ("hi", "12,34,567.891"),
    ] {
        assert_eq!(
            said(locale, "number", 1234567.8912.into()),
            expected,
            "{locale}"
        );
    }
    // Spanish groups from five digits on.
    assert_eq!(said("es", "number", 1234.into()), "1234");
    assert_eq!(said("es", "number", 12345.into()), "12.345");
    assert_eq!(said("en", "number", (-1234.5).into()), "-1,234.5");

    assert_eq!(said("en", "price", 1234.5.into()), "1,234.50");
    assert_eq!(said("de", "price", 0.125.into()), "0,13");
    assert_eq!(said("en", "price", 3.into()), "3.00");
    assert_eq!(said("en", "year", 2026.into()), "2026");
    assert_eq!(said("en", "code", 7.into()), "007");

    assert_eq!(said("en", "items", 1.into()), "1 item");
    assert_eq!(said("en", "items", 12345.into()), "12,345 items");
    assert_eq!(said("en", "place", 22.into()), "22nd");

    // A number written without it is as it was, and text is text.
    assert_eq!(said("de", "plain", 1234567.into()), "1234567");
    assert_eq!(said("de", "number", "many".into()), "many");
    assert_eq!(said("en", "number", f64::INFINITY.into()), "inf");
}

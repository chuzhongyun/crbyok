use std::collections::HashSet;

use axum::http::Method;
use crbyok_server::{
    cursor::protocol::routes::{
        classify, should_route_locally, RouteClass, RouteMethod, RouteSpec, ALWAYS_LOCAL_ROUTES,
        TAB_ROUTES,
    },
    storage::TabMode,
};

fn http_method(method: RouteMethod) -> Method {
    match method {
        RouteMethod::Get => Method::GET,
        RouteMethod::Post => Method::POST,
    }
}

fn other_method(method: RouteMethod) -> Method {
    match method {
        RouteMethod::Get => Method::POST,
        RouteMethod::Post => Method::GET,
    }
}

#[test]
fn route_contract_has_expected_counts_and_methods() {
    assert_eq!(ALWAYS_LOCAL_ROUTES.len(), 35);
    assert_eq!(TAB_ROUTES.len(), 16);
    assert_eq!(
        ALWAYS_LOCAL_ROUTES
            .iter()
            .filter(|route| route.method == RouteMethod::Post)
            .count(),
        33
    );
    assert_eq!(
        ALWAYS_LOCAL_ROUTES
            .iter()
            .filter(|route| route.method == RouteMethod::Get)
            .count(),
        2
    );
    assert!(TAB_ROUTES
        .iter()
        .all(|route| route.method == RouteMethod::Post));
}

#[test]
fn route_contract_is_unique_and_classifies_every_entry() {
    let mut paths = HashSet::new();
    for route in ALWAYS_LOCAL_ROUTES {
        assert!(paths.insert(route.path), "duplicate path: {}", route.path);
        assert_eq!(
            classify(&http_method(route.method), route.path),
            Some(RouteClass::AlwaysLocal),
            "wrong class for {}",
            route.path
        );
    }
    for route in TAB_ROUTES {
        assert!(paths.insert(route.path), "duplicate path: {}", route.path);
        assert_eq!(
            classify(&http_method(route.method), route.path),
            Some(RouteClass::Tab),
            "wrong class for {}",
            route.path
        );
    }
}

#[test]
fn tab_routing_obeys_direct_public_custom_matrix() {
    let modes = [
        (TabMode::Direct, false),
        (TabMode::Public, true),
        (TabMode::Custom, true),
    ];

    for (mode, tab_is_local) in modes {
        for route in ALWAYS_LOCAL_ROUTES {
            assert!(
                should_route_locally(&http_method(route.method), route.path, tab_is_local, false),
                "{} must stay local in {mode:?}",
                route.path
            );
        }
        for route in TAB_ROUTES {
            assert_eq!(
                should_route_locally(&http_method(route.method), route.path, tab_is_local, false),
                tab_is_local,
                "unexpected Tab routing for {} in {mode:?}",
                route.path
            );
        }
    }
}

#[test]
fn unknown_paths_and_methods_stay_on_official_upstream() {
    let modes = [TabMode::Direct, TabMode::Public, TabMode::Custom];
    for mode in modes {
        assert_eq!(classify(&Method::POST, "/unknown.Service/Call"), None);
        let route_tab_locally = mode != TabMode::Direct;
        assert!(!should_route_locally(
            &Method::POST,
            "/unknown.Service/Call",
            route_tab_locally,
            false
        ));

        for route in all_routes() {
            let method = other_method(route.method);
            assert_eq!(
                classify(&method, route.path),
                None,
                "wrong method unexpectedly classified for {}",
                route.path
            );
            assert!(
                !should_route_locally(&method, route.path, route_tab_locally, false),
                "wrong method unexpectedly routed locally for {} in {mode:?}",
                route.path
            );
        }
    }
}

fn all_routes() -> impl Iterator<Item = RouteSpec> {
    ALWAYS_LOCAL_ROUTES.into_iter().chain(TAB_ROUTES)
}

#[test]
fn native_run_does_not_enter_the_plain_http_backend_route_table() {
    let run = crbyok_server::cursor::protocol::routes::RUN;
    assert_eq!(run.method, RouteMethod::Post);
    assert_eq!(run.path, "/agent.v1.AgentService/Run");
    assert_eq!(classify(&Method::POST, run.path), None);
    assert!(!should_route_locally(&Method::POST, run.path, true, true));
}

#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::prelude::*;
use rhumbly_adapters::application::{AppCategory, AppFact, AppLimits, adapters};
use rhumbly_core::Certainty;

const PATHS: [&str; 5] = [
    "Program.cs",
    "routes.php",
    "Dockerfile",
    "compose.dev.yaml",
    ".github/workflows/ci.yml",
];

fn extract(path: &str, source: &str) -> Vec<AppFact> {
    let limits = AppLimits::default();
    let facts: Vec<_> = adapters()
        .iter()
        .filter(|adapter| adapter.supports(path))
        .flat_map(|adapter| adapter.extract(path, source.as_bytes(), limits).facts)
        .collect();
    assert!(facts.iter().all(|fact| {
        let range = fact.byte_range;
        range.start() < range.end() && range.end() <= source.len() as u64
    }));
    facts
}

fn has_text(facts: &[AppFact], expected: &str) {
    assert!(
        facts.iter().any(|fact| fact.name.contains(expected)
            || fact
                .target
                .as_deref()
                .is_some_and(|target| target.contains(expected))),
        "missing {expected:?} in facts {facts:?}"
    );
}

#[test]
fn aspnet_extracts_controller_and_minimal_routes_di_and_middleware() {
    let facts = extract(
        PATHS[0],
        r#"
        [Route("api/widgets")]
        class WidgetsController : ControllerBase {
            [HttpGet("{id}")]
            public void Read() {}
        }
        class Startup {
            void Configure(IApplicationBuilder app) {
                app.UseRouting();
            }
            void ConfigureServices(IServiceCollection services) {
                services.AddScoped<IStore, Store>();
            }
        }
        "#,
    );
    for expected in ["api/widgets", "{id}", "IStore", "Store", "UseRouting"] {
        has_text(&facts, expected);
    }
    assert!(facts.iter().any(|fact| {
        fact.category == AppCategory::Route
            && fact.certainty == Certainty::Inferred
            && fact.name.contains("api/widgets/{id}")
    }));
    assert!(facts.iter().any(|fact| {
        fact.category == AppCategory::DiRegistration
            && fact.name == "IStore"
            && fact.target.as_deref() == Some("Store")
    }));
    has_text(
        &extract(PATHS[0], r#"app.MapPost("/widgets", handler);"#),
        "/widgets",
    );
}

#[test]
fn php_extracts_laravel_and_symfony_routes_and_bindings() {
    let facts = extract(
        PATHS[1],
        r#"<?php
        Route::get('/widgets', [WidgetController::class, 'index']);
        class Provider {
            public function register() {
                $this->app->singleton(WidgetStore::class, SqlStore::class);
            }
        }
        class Controller {
            #[Route('/health')]
            public function health() {}
        }
        "#,
    );
    for expected in ["/widgets", "/health", "WidgetStore", "SqlStore"] {
        has_text(&facts, expected);
    }
}

#[test]
fn docker_extracts_declared_images_ports_and_commands_without_env_or_arg_values() {
    let facts = extract(
        PATHS[2],
        "FROM alpine:3.22\nARG PRIVATE=arg-sentinel\nENV PRIVATE=env-sentinel\nEXPOSE 8080/tcp\nENTRYPOINT [\"/server\"]\nCMD [\"serve\"]\n",
    );
    for expected in ["alpine:3.22", "8080", "/server", "serve"] {
        has_text(&facts, expected);
    }
    let rendered = format!("{facts:?}");
    for secret in ["arg-sentinel", "env-sentinel"] {
        assert!(!rendered.contains(secret));
    }
}

#[test]
fn compose_extracts_services_ports_build_and_dependency_edges() {
    let facts = extract(
        PATHS[3],
        r#"services:
  web:
    build: ./web
    ports:
      - "8080:80"
    depends_on:
      - db
  db:
    image: postgres:17
"#,
    );
    for expected in ["web", "./web", "8080:80", "db", "postgres:17"] {
        has_text(&facts, expected);
    }
    assert!(facts.iter().any(|fact| {
        fact.category == AppCategory::Dependency
            && fact.name == "web"
            && fact.target.as_deref() == Some("db")
    }));
}

#[test]
fn github_actions_extracts_triggers_jobs_edges_and_uses_without_secret_values() {
    let facts = extract(
        PATHS[4],
        r#"on: [push, pull_request]
env:
  uses: workflow-env-sentinel
jobs:
  build:
    steps:
      - uses: actions/checkout@v4
        env:
          uses: step-env-sentinel
  deploy:
    needs: [build]
    uses: owner/repo/.github/workflows/reusable.yml@main
    secrets:
      uses: workflow-secret-sentinel
"#,
    );
    for expected in [
        "push",
        "pull_request",
        "build",
        "deploy",
        "actions/checkout@v4",
        "owner/repo/.github/workflows/reusable.yml@main",
    ] {
        has_text(&facts, expected);
    }
    assert!(facts.iter().any(|fact| {
        fact.category == AppCategory::Dependency
            && fact.name == "deploy"
            && fact.target.as_deref() == Some("build")
    }));
    assert!(!format!("{facts:?}").contains("-sentinel"));
}

proptest! {
    #[test]
    fn arbitrary_and_constructive_inputs_stay_within_limits(
        bytes in prop::collection::vec(any::<u8>(), 0..256),
        ceiling in 0..512usize,
        max_facts in 0..5usize,
        max_depth in 0..12usize,
    ) {
        for (path, seed) in PATHS.into_iter().zip([
            "app.MapGet(\"/health\", Handler);",
            "<?php Route::get('/health', 'handler');",
            "FROM alpine\nEXPOSE 80\n",
            "services:\n  web:\n    image: alpine\n",
            "on: push\njobs:\n  deploy:\n    uses: owner/workflow.yml@main\n",
        ]) {
            let limits = AppLimits { max_input_bytes: ceiling, max_facts, max_depth, ..AppLimits::default() };
            let mut structured = seed.as_bytes().to_vec();
            structured.extend_from_slice(&bytes);
            for source in [bytes.as_slice(), &structured] {
                for adapter in adapters() {
                    let result = adapter.extract(path, source, limits);
                    prop_assert!(result.facts.len() <= max_facts);
                    if source.len() > ceiling {
                        prop_assert!(result.facts.is_empty());
                    }
                    for fact in result.facts {
                        prop_assert!(fact.byte_range.start() <= fact.byte_range.end());
                        prop_assert!(fact.byte_range.end() <= source.len() as u64);
                    }
                }
            }
        }
    }
}

#[test]
fn aspnet_map_methods_emits_each_literal_verb_and_resolves_groups() {
    let facts = extract(
        "Program.cs",
        r#"
        app.MapMethods("/direct", ["GET", "HEAD"], Handler);
        app.MapMethods("/mixed", new[] { KnownVerb, "OPTIONS" }, Handler);
        var group = app.MapGroup("/api/v1/alerts/").RequireAuthorization();
        group.MapMethods("/summary", new[] { "GET", "HEAD" }, Handler);
        group.MapPost("", Handler);
        var nested = group.MapGroup("/subscriptions");
        nested.MapDelete("/{id}", Handler);
        "#,
    );
    for (name, verb, certainty) in [
        ("/direct", "GET", Certainty::Explicit),
        ("/direct", "HEAD", Certainty::Explicit),
        ("/mixed", "OPTIONS", Certainty::Explicit),
        ("/api/v1/alerts/summary", "GET", Certainty::Inferred),
        ("/api/v1/alerts/summary", "HEAD", Certainty::Inferred),
        ("/api/v1/alerts", "POST", Certainty::Inferred),
        (
            "/api/v1/alerts/subscriptions/{id}",
            "DELETE",
            Certainty::Inferred,
        ),
    ] {
        assert!(
            facts.iter().any(|fact| {
                fact.category == AppCategory::Route
                    && fact.name == name
                    && fact.target.as_deref() == Some(verb)
                    && fact.certainty == certainty
            }),
            "missing {verb} {name} ({certainty:?}) in {facts:?}"
        );
    }
}

#[test]
fn aspnet_resolves_unambiguous_helper_group_parameters() {
    let facts = extract(
        "Endpoints.cs",
        r#"
        class Endpoints {
            void Register(IEndpointRouteBuilder endpoints) {
                var alerts = endpoints.MapGroup("/alerts");
                MapAlerts(alerts);
                MapAmbiguous(alerts);
                MapAmbiguous(endpoints.MapGroup("/other"));
                var runtime = endpoints.MapGroup(prefix);
                runtime.MapGet("/runtime", Handler);
            }
            void MapAlerts(RouteGroupBuilder routes) {
                routes.MapGet("/summary", Handler);
            }
            void MapAmbiguous(RouteGroupBuilder routes) {
                routes.MapGet("/ambiguous", Handler);
            }
        }
        "#,
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.name == "/alerts/summary" && fact.certainty == Certainty::Inferred),
        "{facts:?}"
    );
    assert!(
        !facts
            .iter()
            .any(|fact| fact.certainty == Certainty::Inferred
                && (fact.name.ends_with("/ambiguous") || fact.name.ends_with("/runtime")))
    );
}

/// Certainty of the only route fact with this name and verb.
fn route_certainty(facts: &[AppFact], name: &str, verb: &str) -> Certainty {
    let found: Vec<_> = facts
        .iter()
        .filter(|fact| fact.category == AppCategory::Route)
        .filter(|fact| fact.name == name && fact.target.as_deref() == Some(verb))
        .collect();
    assert_eq!(found.len(), 1, "{verb} {name} in {facts:?}");
    found[0].certainty
}

#[test]
fn aspnet_route_with_an_unresolved_group_prefix_is_not_explicit() {
    let facts = extract(
        "A.cs",
        r#"
        public static class A { public static void Go(WebApplication app) {
            var plain = app.MapGroup("/plain"); plain.MapGet("/", () => 1);
            var filter = app.MapGroup("/filter").AddEndpointFilter<MyFilter>();
            filter.MapGet("/filtered", () => 1);
            var unknown = app.MapGroup("/unknown").UnknownConvention();
            unknown.MapGet("/unknown-local", () => 1);
            app.MapGroup(prefix).MapPut("/computed", () => 1);
            this.routes.MapPatch("/member", () => 1);
        } }
        public static class B {
            public static void MapOther(this RouteGroupBuilder parent) {
                var g = parent.MapGroup("/ext"); g.MapGet("/extension", () => 1);
            }
            public static void Map(RouteGroupBuilder parent) { parent.MapPost("/direct", () => 1); }
            public static void Any(IEndpointRouteBuilder app) { app.MapDelete("/maybe", () => 1); }
        }
        "#,
    );
    assert_eq!(
        route_certainty(&facts, "/plain/", "GET"),
        Certainty::Inferred
    );
    assert_eq!(
        route_certainty(&facts, "/filter/filtered", "GET"),
        Certainty::Inferred
    );
    for (name, verb) in [
        ("/unknown-local", "GET"),
        ("/computed", "PUT"),
        ("/member", "PATCH"),
        ("/extension", "GET"),
        ("/direct", "POST"),
        ("/maybe", "DELETE"),
    ] {
        assert_eq!(
            route_certainty(&facts, name, verb),
            Certainty::Unresolved,
            "{verb} {name}"
        );
    }
}

#[test]
fn aspnet_route_on_the_application_itself_stays_explicit() {
    let facts = extract(
        "Program.cs",
        r#"
        var web = WebApplication.CreateBuilder(args).Build();
        web.MapGet("/built", () => 1);
        class Startup {
            void Typed(WebApplication site) { site.MapPost("/typed", () => 1); }
            void Configure(IApplicationBuilder app) {
                app.UseEndpoints(endpoints => { endpoints.MapPut("/endpoints", () => 1); });
            }
            void Forward(WebApplication app) { Helper(app); }
            void Helper(IEndpointRouteBuilder routes) { routes.MapDelete("/forwarded", () => 1); }
        }
        "#,
    );
    for (name, verb) in [("/built", "GET"), ("/typed", "POST"), ("/endpoints", "PUT")] {
        assert_eq!(
            route_certainty(&facts, name, verb),
            Certainty::Explicit,
            "{verb} {name}"
        );
    }
    assert_eq!(
        route_certainty(&facts, "/forwarded", "DELETE"),
        Certainty::Inferred
    );
}

mod application {
    mod laravel;
    mod php_relevance;
}

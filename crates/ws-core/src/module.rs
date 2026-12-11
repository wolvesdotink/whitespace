//! The `Module` trait and the registry that assembles modules into an app.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use sqlx::PgPool;
use utoipa_axum::router::OpenApiRouter;

use crate::auth::RequestVerifier;
use crate::dispatch::Subscription;
use crate::migrate::{self, Migration};
use crate::name::{validate_handler_name, validate_module_name, validate_topic};
use crate::{Error, dispatch};

/// Shared state for route handlers and event handlers.
///
/// Modules publish events with [`publish`](crate::publish) on a transaction
/// they open from [`AppState::pool`]. Routes that require a signed request
/// use the [`RequestVerifier`] through the
/// [`SignedRequest`](crate::SignedRequest) extractor.
#[derive(Clone)]
pub struct AppState {
    pool: PgPool,
    verifier: Option<Arc<dyn RequestVerifier>>,
}

impl AppState {
    /// Creates the state around a connection pool, without a request
    /// verifier. Routes that require a signed request then answer 500.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            verifier: None,
        }
    }

    /// Sets the verifier that [`SignedRequest`](crate::SignedRequest) uses.
    pub fn with_request_verifier(mut self, verifier: impl RequestVerifier) -> Self {
        self.verifier = Some(Arc::new(verifier));
        self
    }

    /// The Postgres pool.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The request verifier, if one is set.
    pub fn request_verifier(&self) -> Option<&dyn RequestVerifier> {
        self.verifier.as_deref()
    }
}

impl fmt::Debug for AppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppState")
            .field("pool", &self.pool)
            .field("request_verifier", &self.verifier.is_some())
            .finish()
    }
}

/// A backend feature, compiled into the app.
///
/// A module owns the Postgres schema named after it. Its migrations run in
/// that schema, and it must not read or write another module's schema.
/// Modules talk to each other only through events.
///
/// [`ModuleRegistry::register`] calls each method once, so they should
/// return the same values every time and do no I/O.
pub trait Module: Send + Sync + 'static {
    /// The module's stable name. It is also the name of its Postgres schema
    /// and the prefix of its routes and handler names, so it must never
    /// change. See [`validate_module_name`](crate::validate_module_name) for
    /// the rules.
    fn name(&self) -> &'static str;

    /// The module's migrations in version order. Defaults to none.
    fn migrations(&self) -> Vec<Migration> {
        Vec::new()
    }

    /// The module's HTTP routes and their OpenAPI description. The registry
    /// mounts them under `/{name}`. Defaults to none.
    ///
    /// Add routes with [`OpenApiRouter::routes`] and the
    /// [`utoipa_axum::routes!`] macro over handlers annotated with
    /// `#[utoipa::path]`. That way a route and its documentation come from
    /// the same place and cannot drift apart. [`OpenApiRouter::route`] also
    /// exists, but it adds nothing to the API description, so do not use it
    /// for API endpoints.
    ///
    /// Start from [`OpenApiRouter::default`]: the registry keeps only the
    /// paths and components of the returned description, so its `info`
    /// section is ignored.
    fn routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
    }

    /// The events the module handles. Defaults to none.
    fn subscriptions(&self) -> Vec<Subscription> {
        Vec::new()
    }
}

/// A subscription together with the module that declared it.
#[derive(Clone)]
pub(crate) struct ModuleSubscription {
    pub(crate) module: &'static str,
    pub(crate) subscription: Subscription,
}

impl ModuleSubscription {
    /// The name stored in the database: `{module}.{handler}`. Prefixing the
    /// module keeps handler names from two modules apart.
    pub(crate) fn qualified_handler(&self) -> String {
        format!("{}.{}", self.module, self.subscription.handler())
    }
}

struct RegisteredModule {
    name: &'static str,
    migrations: Vec<Migration>,
    routes: OpenApiRouter<AppState>,
}

/// Collects the modules of an app and checks them before anything runs.
#[derive(Default)]
pub struct ModuleRegistry {
    modules: Vec<RegisteredModule>,
    subscriptions: Vec<ModuleSubscription>,
}

impl ModuleRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a module.
    ///
    /// Fails, and leaves the registry unchanged, if the module's name is
    /// invalid or taken, its migration versions do not strictly increase,
    /// or a subscription has an invalid topic or handler name or repeats
    /// a topic and handler pair.
    pub fn register<M: Module>(&mut self, module: M) -> Result<&mut Self, Error> {
        let name = module.name();
        validate_module_name(name)?;
        if self.modules.iter().any(|m| m.name == name) {
            return Err(Error::DuplicateModule(name.to_owned()));
        }

        let migrations = module.migrations();
        migrate::validate_migrations(name, &migrations)?;

        let subscriptions = module.subscriptions();
        let mut seen = HashSet::new();
        for subscription in &subscriptions {
            validate_topic(subscription.topic())?;
            validate_handler_name(subscription.handler())?;
            if !seen.insert((subscription.topic(), subscription.handler())) {
                return Err(Error::DuplicateSubscription {
                    module: name.to_owned(),
                    handler: subscription.handler().to_owned(),
                    topic: subscription.topic().to_owned(),
                });
            }
        }

        self.modules.push(RegisteredModule {
            name,
            migrations,
            routes: module.routes(),
        });
        self.subscriptions
            .extend(
                subscriptions
                    .into_iter()
                    .map(|subscription| ModuleSubscription {
                        module: name,
                        subscription,
                    }),
            );
        Ok(self)
    }

    /// The names of the registered modules, in registration order.
    pub fn module_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.modules.iter().map(|m| m.name)
    }

    /// Each module's migrations, in registration order.
    pub fn migrations(&self) -> impl Iterator<Item = (&'static str, &[Migration])> + '_ {
        self.modules
            .iter()
            .map(|m| (m.name, m.migrations.as_slice()))
    }

    /// Every subscription as `(module, subscription)`, in registration
    /// order. The handler name stored in the database is
    /// `{module}.{handler}`.
    pub fn subscriptions(&self) -> impl Iterator<Item = (&'static str, &Subscription)> + '_ {
        self.subscriptions
            .iter()
            .map(|s| (s.module, &s.subscription))
    }

    pub(crate) fn module_subscriptions(&self) -> &[ModuleSubscription] {
        &self.subscriptions
    }

    /// All module routes in one router, together with their OpenAPI paths
    /// and components. Each module's routes are nested under `/{name}`,
    /// in the router and in the description alike, so two modules can never
    /// claim the same path.
    pub fn router(&self) -> OpenApiRouter<AppState> {
        self.modules
            .iter()
            .fold(OpenApiRouter::default(), |router, m| {
                router.nest(&format!("/{}", m.name), m.routes.clone())
            })
    }

    /// Brings the database up to date for this set of modules.
    ///
    /// Runs ws-core's own migrations, then each module's migrations in
    /// registration order (see [`migrate`](crate::migrate)), then records
    /// every subscription. Subscriptions are recorded here rather than when
    /// a dispatcher starts because `publish` reads them: running this before
    /// new code starts serving means no event published by that code misses
    /// a handler it declares.
    ///
    /// Safe to run from several processes at once.
    pub async fn migrate(&self, pool: &PgPool) -> Result<(), Error> {
        migrate::migrate_core(pool).await?;
        for module in &self.modules {
            migrate::migrate(pool, module.name, &module.migrations).await?;
        }
        dispatch::record_subscriptions(pool, &self.subscriptions).await
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde::{Deserialize, Serialize};
    use tower::ServiceExt;
    use utoipa_axum::routes;

    use super::*;
    use crate::{Delivery, Event};

    #[derive(Serialize, Deserialize)]
    struct Ping;
    impl Event for Ping {
        const TOPIC: &'static str = "test.ping";
    }

    struct Fake {
        name: &'static str,
        migrations: Vec<Migration>,
        handlers: Vec<&'static str>,
    }

    impl Fake {
        fn named(name: &'static str) -> Self {
            Self {
                name,
                migrations: Vec::new(),
                handlers: Vec::new(),
            }
        }
    }

    impl Module for Fake {
        fn name(&self) -> &'static str {
            self.name
        }
        fn migrations(&self) -> Vec<Migration> {
            self.migrations.clone()
        }
        fn routes(&self) -> OpenApiRouter<AppState> {
            OpenApiRouter::default().routes(routes!(health))
        }
        fn subscriptions(&self) -> Vec<Subscription> {
            self.handlers
                .iter()
                .map(|&h| {
                    Subscription::new(h, |_state, _delivery: Delivery<Ping>| async { Ok(()) })
                })
                .collect()
        }
    }

    /// Answers with a fixed text.
    #[utoipa::path(get, path = "/health", responses((status = 200, body = String)))]
    async fn health() -> &'static str {
        "ok"
    }

    #[test]
    fn rejects_duplicate_module_names() {
        let mut registry = ModuleRegistry::new();
        assert!(registry.register(Fake::named("posts")).is_ok());
        assert!(matches!(
            registry.register(Fake::named("posts")),
            Err(Error::DuplicateModule(name)) if name == "posts"
        ));
        assert_eq!(registry.module_names().collect::<Vec<_>>(), ["posts"]);
    }

    #[test]
    fn rejects_invalid_and_reserved_module_names() {
        let mut registry = ModuleRegistry::new();
        for name in ["Posts", "ws_core", "", "9lives"] {
            assert!(matches!(
                registry.register(Fake::named(name)),
                Err(Error::InvalidName { .. })
            ));
        }
        assert_eq!(registry.module_names().count(), 0);
    }

    #[test]
    fn rejects_bad_migration_lists() {
        let mut registry = ModuleRegistry::new();
        let mut module = Fake::named("posts");
        module.migrations = vec![Migration::new(2, "b", ""), Migration::new(1, "a", "")];
        assert!(matches!(
            registry.register(module),
            Err(Error::InvalidMigrations { .. })
        ));
    }

    #[test]
    fn rejects_bad_subscriptions_and_leaves_registry_unchanged() {
        let mut registry = ModuleRegistry::new();
        let mut duplicate = Fake::named("feed");
        duplicate.handlers = vec!["on_ping", "on_ping"];
        assert!(matches!(
            registry.register(duplicate),
            Err(Error::DuplicateSubscription { .. })
        ));
        let mut invalid = Fake::named("feed");
        invalid.handlers = vec!["On Ping"];
        assert!(matches!(
            registry.register(invalid),
            Err(Error::InvalidName { .. })
        ));
        assert_eq!(registry.module_names().count(), 0);
        assert_eq!(registry.subscriptions().count(), 0);
    }

    #[test]
    fn same_handler_name_in_two_modules_is_qualified_apart() -> Result<(), Error> {
        let mut registry = ModuleRegistry::new();
        let mut a = Fake::named("a");
        a.handlers = vec!["on_ping"];
        let mut b = Fake::named("b");
        b.handlers = vec!["on_ping"];
        registry.register(a)?.register(b)?;
        let names: Vec<String> = registry
            .module_subscriptions()
            .iter()
            .map(ModuleSubscription::qualified_handler)
            .collect();
        assert_eq!(names, ["a.on_ping", "b.on_ping"]);
        Ok(())
    }

    #[tokio::test]
    async fn router_nests_each_module_under_its_name() -> Result<(), Box<dyn std::error::Error>> {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Fake::named("a"))?
            .register(Fake::named("b"))?;
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")?;
        let (router, openapi) = registry.router().split_for_parts();
        let app = router.with_state(AppState::new(pool));

        let paths: Vec<&String> = openapi.paths.paths.keys().collect();
        assert_eq!(paths, ["/a/health", "/b/health"]);

        for (path, status) in [
            ("/a/health", StatusCode::OK),
            ("/b/health", StatusCode::OK),
            ("/health", StatusCode::NOT_FOUND),
        ] {
            let request = Request::builder().uri(path).body(Body::empty())?;
            let response = app.clone().oneshot(request).await?;
            assert_eq!(response.status(), status, "{path}");
        }
        Ok(())
    }
}

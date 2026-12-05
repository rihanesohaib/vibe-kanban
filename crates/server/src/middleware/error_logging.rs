use axum::{
    extract::{MatchedPath, OriginalUri, Request},
    middleware::Next,
    response::Response,
};

pub async fn log_server_errors(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    // Path only: query strings can carry one-time codes or tokens.
    let path = request
        .extensions()
        .get::<OriginalUri>()
        .map(|original| original.0.path().to_owned())
        .unwrap_or_else(|| request.uri().path().to_owned());
    let matched_path = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_owned());

    let response = next.run(request).await;

    if response.status().is_server_error() {
        tracing::error!(
            method = %method,
            path = %path,
            matched_path = matched_path.as_deref().unwrap_or("<unmatched>"),
            status = %response.status(),
            "API request returned server error"
        );
    }

    response
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
        middleware::from_fn,
        routing::get,
    };
    use tower::ServiceExt;
    use tracing::{
        Subscriber,
        field::{Field, Visit},
        subscriber::set_default,
    };

    use super::log_server_errors;

    type LoggedField = (String, String);
    type LoggedEvent = Vec<LoggedField>;

    #[derive(Clone)]
    struct Capture(Arc<Mutex<Vec<LoggedEvent>>>);

    struct VisitFields(LoggedEvent);

    impl Visit for VisitFields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .push((field.name().to_string(), format!("{value:?}")));
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push((field.name().to_string(), value.to_string()));
        }
    }

    impl Subscriber for Capture {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::ERROR
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = VisitFields(Vec::new());
            event.record(&mut fields);
            self.0.lock().expect("log lock").push(fields.0);
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }

    fn rendered(events: &[LoggedEvent]) -> String {
        events
            .iter()
            .flat_map(|event| event.iter().map(|(_, value)| value.clone()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    async fn call(uri: &str, status: StatusCode) -> (StatusCode, Vec<LoggedEvent>) {
        let app = Router::new()
            .route("/api/invite", get(move || async move { status }))
            .layer(from_fn(log_server_errors));
        let capture = Capture(Arc::new(Mutex::new(Vec::new())));
        let guard = set_default(capture.clone());
        let response = app
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        drop(guard);
        let events = capture.0.lock().expect("log lock").clone();
        (response.status(), events)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn server_error_log_drops_query_string() {
        let secret = "ONE_TIME_SECRET";
        let (status, events) = call(
            &format!("/api/invite?code={secret}&sig=presigned-signature"),
            StatusCode::INTERNAL_SERVER_ERROR,
        )
        .await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(events.len(), 1, "{events:?}");
        let path = events[0]
            .iter()
            .find(|(name, _)| name == "path")
            .map(|(_, value)| value.as_str())
            .expect("path field");
        assert!(path.contains("/api/invite"), "{path}");
        assert!(!path.contains('?'), "{path}");
        assert!(!path.contains(secret), "{path}");

        let text = rendered(&events);
        assert!(!text.contains(secret), "{text}");
        assert!(!text.contains("presigned-signature"), "{text}");
        assert!(text.contains("500"), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn client_error_is_not_logged() {
        let secret = "ONE_TIME_SECRET";
        let (status, events) =
            call(&format!("/api/invite?code={secret}"), StatusCode::NOT_FOUND).await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(events.is_empty(), "{events:?}");
    }
}

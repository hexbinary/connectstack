//! The exercise catalog, from a mock of Garmin's two public files.

mod common;

use common::*;
use wiremock::matchers::{header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn the_catalog_is_fetched_without_a_token_and_searchable() {
    let server = MockServer::start().await;
    let dir = format!("{}/tests/fixtures/exercises", env!("CARGO_MANIFEST_DIR"));
    for (p, file) in [
        ("/web-data/exercises/Exercises.json", "Exercises.json"),
        (
            "/web-translations/exercise_types/exercise_types.properties",
            "exercise_types.properties",
        ),
    ] {
        // Never sent the account's token: these files are public.
        Mock::given(method("GET"))
            .and(path(p))
            .and(header_exists("authorization"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(std::fs::read(format!("{dir}/{file}")).unwrap()),
            )
            .expect(1)
            .mount(&server)
            .await;
    }

    let catalog = logged_in(&server).exercises().await.unwrap();
    assert_eq!(catalog.all().len(), 3);
    assert_eq!(catalog.categories(), ["BENCH_PRESS", "SQUAT"]);
    let found = catalog.search("goblet");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].display_name.as_deref(), Some("Goblet Squat"));
    assert_eq!(found[0].primary_muscles, ["QUADS", "GLUTES"]);
    assert!(catalog.contains("BENCH_PRESS", Some("DUMBBELL_BENCH_PRESS")));
    assert!(!catalog.contains("BENCH_PRESS", Some("GOBLET_SQUAT")));
    // Serializable, for a caller's cache.
    let json = serde_json::to_string(&catalog).unwrap();
    let again: connectstack::exercises::Exercises = serde_json::from_str(&json).unwrap();
    assert_eq!(again, catalog);
}

//! The social profile and user settings, against a mock Garmin.

mod common;

use common::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn the_social_profile_is_typed_and_loses_nothing() {
    let server = MockServer::start().await;
    let body = fixture("profile/social_profile.json");
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&body))
        .expect(1)
        .mount(&server)
        .await;

    let profile = logged_in(&server).social_profile().await.unwrap();
    assert_eq!(profile.display_name, "synthetic-display-name");
    assert_eq!(profile.full_name.as_deref(), Some("Synthetic Person"));
    assert_eq!(serde_json::to_value(&profile).unwrap(), body);
    // Debug shows the unmodelled fields' names, not their values.
    let shown = format!("{:?}", profile.extra);
    assert!(
        shown.contains("location") && !shown.contains("Nowhere"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_profile_without_a_display_name_is_a_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/userprofile-service/socialProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": 1})))
        .mount(&server)
        .await;
    let err = logged_in(&server).social_profile().await.unwrap_err();
    assert!(
        matches!(err, connectstack::Error::Decode { ref path } if path == "displayName"),
        "{err:?}"
    );
}

use prism_protocol::MovieBrowseResponse;
use serde_json::json;
use uuid::Uuid;

#[test]
fn movie_previews_are_optional_and_keyed_by_original_poster_uuid() {
    let mut json = json!({"items": [], "total": 0, "genres": [], "decades": []});
    let legacy: MovieBrowseResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(legacy.poster_previews.is_empty());
    assert_eq!(serde_json::to_value(legacy).unwrap(), json);

    let poster = Uuid::new_v4();
    let thumbnail = Uuid::new_v4();
    json["poster_previews"] = json!({
        (poster.to_string()): {"thumbnail_artifact_id": thumbnail, "preview_jpeg": "/9j/2Q=="}
    });
    let page: MovieBrowseResponse = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(
        page.poster_previews[&poster].thumbnail_artifact_id,
        thumbnail
    );
    assert_eq!(serde_json::to_value(page).unwrap(), json);
}

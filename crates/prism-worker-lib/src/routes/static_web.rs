use axum::body::Body;
use axum::http::{header, StatusCode, Uri};
use axum::response::Response;
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../apps/web/dist"]
struct WebAssets;

pub async fn serve_embedded_web(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    if raw_path.starts_with("api/") {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("not found"))
            .unwrap();
    }

    // A folder path serves its own index.html (the Cast receiver lives at `/cast-receiver/`).
    let folder_index;
    let candidate = if raw_path.is_empty() {
        "index.html"
    } else if raw_path.ends_with('/') {
        folder_index = format!("{raw_path}index.html");
        folder_index.as_str()
    } else {
        raw_path
    };

    if let Some(asset) = WebAssets::get(candidate) {
        let content_type = if candidate.ends_with(".mjs") || candidate.ends_with(".js") {
            "text/javascript; charset=utf-8".to_string()
        } else if candidate.ends_with(".wasm") {
            "application/wasm".to_string()
        } else {
            mime_guess::from_path(candidate)
                .first_or_octet_stream()
                .as_ref()
                .to_string()
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(asset.data.into_owned()))
            .unwrap();
    }

    // SPA fallback to index.html
    if let Some(index) = WebAssets::get("index.html") {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(index.data.into_owned()))
            .unwrap();
    }

    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(
            "Prism Web UI bundle not built yet. Run `pnpm build` then rebuild prism-worker.",
        ))
        .unwrap()
}

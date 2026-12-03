use prism_protocol::PrismApiDoc;
use utoipa::OpenApi;

fn main() {
    let doc = PrismApiDoc::openapi();
    let json = serde_json::to_string_pretty(&doc).expect("failed to serialize OpenAPI spec");
    println!("{json}");
}

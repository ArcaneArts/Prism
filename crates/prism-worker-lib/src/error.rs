use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use prism_core::PrismError;
use prism_protocol::ApiErrorResponse;

#[derive(Debug)]
pub struct AppError(pub PrismError);

impl From<PrismError> for AppError {
    fn from(value: PrismError) -> Self {
        Self(value)
    }
}

impl AppError {
    pub(crate) fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.0.http_status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = ApiErrorResponse {
            code: self.0.error_code().to_string(),
            message: self.0.to_string(),
            blocking_upload: match self.0 {
                PrismError::UploadBlocksRemoval { upload, .. } => Some(*upload),
                _ => None,
            },
        };
        (status, Json(body)).into_response()
    }
}

pub type AppResult<T> = std::result::Result<T, AppError>;

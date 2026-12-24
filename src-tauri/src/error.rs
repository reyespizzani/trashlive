use serde::Serialize;

/// Error sent to the frontend: `code` drives the behavior, `message` is the text
/// shown to the user.
#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, AppError>;

impl AppError {
    pub fn failed(message: impl Into<String>) -> Self {
        Self { code: "failed", message: message.into() }
    }

    pub fn cancelled() -> Self {
        Self { code: "cancelled", message: "Cancelled.".into() }
    }

    /// The video carries Trashlive's mark.
    pub fn already_light() -> Self {
        Self {
            code: "already_light",
            message: "Trashlive already compressed this video.".into(),
        }
    }

    /// It was attempted, but the result is not worth it.
    pub fn no_gain() -> Self {
        Self {
            code: "no_gain",
            message: "This video is already highly optimized; it can't get any smaller without losing quality."
                .into(),
        }
    }
}

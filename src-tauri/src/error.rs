use serde::Serialize;

/// Error que llega al frontend: `code` decide el comportamiento, `message` es
/// el texto para el usuario.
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
        Self { code: "cancelled", message: "Cancelado.".into() }
    }

    pub fn already_light() -> Self {
        Self {
            code: "already_light",
            message: "Este video ya es ligero. No hace falta aplastarlo.".into(),
        }
    }
}

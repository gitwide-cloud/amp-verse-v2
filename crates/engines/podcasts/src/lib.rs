mod ads;
#[path = "../../chapters.rs"]
mod chapters;
pub mod feed;
#[path = "../../quicktime.rs"]
mod quicktime;
use std::path::Path;
pub fn supported(p: &Path) -> bool {
    p.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "m4b" | "aac"
        )
    })
}

pub mod cache;
mod discovery;
mod engine;
pub mod transfer;
pub mod wire;
use amp_engine_sdk::{ApiError, ErrorCode};
pub use engine::Podcasts;
fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the podcast address or parameters.",
    )
}
fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "Feed, episode or download not found.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Could not retrieve or save this podcast.",
    )
}
#[cfg(test)]
mod tests;

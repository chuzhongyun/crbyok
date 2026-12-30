pub use web_identity as auth;
pub mod store;

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum Error {
    Unauthorized,
    Forbidden,
    Missing,
    Conflict,
    Unavailable,
    Invalid,
    Limit,
}
pub type Result<T> = std::result::Result<T, Error>;
impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::RowNotFound => Self::Missing,
            sqlx::Error::Database(ref err) if err.is_unique_violation() => Self::Conflict,
            _ => Self::Unavailable,
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::Missing => StatusCode::NOT_FOUND,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::Invalid => StatusCode::BAD_REQUEST,
            Self::Limit => StatusCode::TOO_MANY_REQUESTS,
        }
        .into_response()
    }
}
fn random() -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    Ok(bytes)
}
fn digest(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}
pub mod account_center;
pub mod api;
pub mod enrollment;
pub mod events;
mod login;
pub mod presence;
pub mod revocation;
pub mod tickets;

pub mod activity;
pub mod console;
pub mod site;

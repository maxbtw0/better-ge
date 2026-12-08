use std::fmt;

/// Errors of this crate. Broken files never panic; they produce one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("file too short for a header ({0} bytes)")]
    TooShort(usize),

    #[error("unknown header {0:02x?}")]
    BadHeader([u8; 4]),

    #[error("unsupported version {0} (big-endian versions 2/3 and versions < 4 are not supported)")]
    UnsupportedVersion(u8),

    #[error("implausible entity count {0} (wrong seed or corrupt file?)")]
    BadEntityCount(i32),

    #[error("entity {index}: bad size {size} at offset {offset}")]
    BadEntitySize { index: usize, size: i64, offset: usize },

    #[error("container is truncated at offset {0}")]
    Truncated(usize),

    #[error("{0} trailing bytes after the last entity")]
    TrailingBytes(usize),

    #[error("unexpected end of payload: need {need} bytes at offset {at}, {have} left")]
    Eof { need: u64, at: usize, have: usize },

    #[error("invalid data: {0}")]
    Invalid(String),

    #[error("entity {index} (type {entity_type}): {source}")]
    Entity { index: usize, entity_type: i32, #[source] source: Box<Error> },
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn invalid(msg: impl fmt::Display) -> Self {
        Error::Invalid(msg.to_string())
    }

    pub(crate) fn in_entity(self, index: usize, entity_type: i32) -> Self {
        Error::Entity { index, entity_type, source: Box::new(self) }
    }
}

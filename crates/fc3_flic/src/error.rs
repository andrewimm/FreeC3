#[derive(Debug)]
pub enum FlicError {
    InvalidHeader,
    InvalidDimensions,
    UnsupportedType,
    CorruptedChunk,
}

impl core::fmt::Display for FlicError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            FlicError::InvalidHeader => write!(f, "Invalid FLIC header"),
            FlicError::InvalidDimensions => write!(f, "Invalid FLIC dimensions"),
            FlicError::UnsupportedType => write!(f, "Unsupported FLIC type"),
            FlicError::CorruptedChunk => write!(f, "Corrupted FLIC chunk"),
        }
    }
}

impl std::error::Error for FlicError {}

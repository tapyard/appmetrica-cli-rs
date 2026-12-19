use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Usage,
    Token,
    Api,
    Quota,
    Preparing,
    Network,
}

impl ErrorKind {
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorKind::Usage => 2,
            ErrorKind::Token => 3,
            ErrorKind::Api => 4,
            ErrorKind::Quota => 5,
            ErrorKind::Preparing => 6,
            ErrorKind::Network => 7,
        }
    }

    fn word(self) -> &'static str {
        match self {
            ErrorKind::Usage => "usage",
            ErrorKind::Token => "token",
            ErrorKind::Api => "api",
            ErrorKind::Quota => "quota",
            ErrorKind::Preparing => "preparing",
            ErrorKind::Network => "network",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
    pub hint: Option<String>,
    /// Set when writing a local file failed (not the server or the network), with the cause;
    /// callers that own the path (e.g. a temp file) replace the advice.
    pub local_write: Option<std::io::ErrorKind>,
}

impl AppError {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        AppError {
            kind,
            message: message.into(),
            hint: None,
            local_write: None,
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Usage, message)
    }

    pub fn token(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Token, message)
    }

    pub fn api(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Api, message)
    }

    pub fn quota(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Quota, message)
    }

    pub fn preparing(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Preparing, message)
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Network, message)
    }

    pub fn with_local_write(mut self, kind: std::io::ErrorKind) -> Self {
        self.local_write = Some(kind);
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error: {}: {}", self.kind.word(), self.message)?;
        if let Some(hint) = &self.hint {
            write!(f, "\nhint: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        let cases = [
            (AppError::usage("m"), 2),
            (AppError::token("m"), 3),
            (AppError::api("m"), 4),
            (AppError::quota("m"), 5),
            (AppError::preparing("m"), 6),
            (AppError::network("m"), 7),
        ];
        for (err, code) in cases {
            assert_eq!(err.kind.exit_code(), code, "{:?}", err.kind);
        }
    }

    #[test]
    fn display_with_hint() {
        let err = AppError::token("no token")
            .with_hint("set APPMETRICA_TOKEN or run: appmetrica-cli-rs auth set");
        assert_eq!(
            err.to_string(),
            "error: token: no token\nhint: set APPMETRICA_TOKEN or run: appmetrica-cli-rs auth set"
        );
    }

    #[test]
    fn kind_words() {
        let words: Vec<String> = [
            AppError::usage("x"),
            AppError::token("x"),
            AppError::api("x"),
            AppError::quota("x"),
            AppError::preparing("x"),
            AppError::network("x"),
        ]
        .iter()
        .map(|e| e.to_string())
        .collect();
        assert_eq!(
            words,
            [
                "error: usage: x",
                "error: token: x",
                "error: api: x",
                "error: quota: x",
                "error: preparing: x",
                "error: network: x"
            ]
        );
    }
}

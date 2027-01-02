//! Error policy shared by HTTP handlers and the job scheduler.
use axum::http::StatusCode;
use std::{error::Error, fmt, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Candidate,
    Session,
    Provider,
    Infrastructure,
}

macro_rules! codes {
    ($($name:ident => $wire:literal),+ $(,)?) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq)]
        pub enum Code { $($name),+ }

        impl Code {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$name => $wire),+ }
            }
            pub fn from_wire(value:&str)->Option<Self>{
                match value { $($wire=>Some(Self::$name),)+ _=>None }
            }
        }
    };
}

codes! {
    ProviderUnavailable => "PROVIDER_UNAVAILABLE",
    ProviderRateLimited => "PROVIDER_RATE_LIMITED",
    ProviderNotFound => "PROVIDER_NOT_FOUND",
    ArtistNotFound => "ARTIST_NOT_FOUND",
    ReleaseNotFound => "RELEASE_NOT_FOUND",
    TrackNotFound => "TRACK_NOT_FOUND",
    MediaAgeRestricted => "MEDIA_AGE_RESTRICTED",
    MediaPremiumRequired => "MEDIA_PREMIUM_REQUIRED",
    MediaUnavailable => "MEDIA_UNAVAILABLE",
    JobNotFound => "JOB_NOT_FOUND",
    JobLimitReached => "JOB_LIMIT_REACHED",
    SubscriptionNotFound => "SUBSCRIPTION_NOT_FOUND",
    FileNotFound => "FILE_NOT_FOUND",
    MatchFailed => "MATCH_FAILED",
    DownloadFailed => "DOWNLOAD_FAILED",
    InvalidAudio => "INVALID_AUDIO",
    TaggingFailed => "TAGGING_FAILED",
    AlreadyExists => "ALREADY_EXISTS",
    PathConflict => "PATH_CONFLICT",
    Conflict => "STALE_REPAIR",
    JobCancelled => "JOB_CANCELLED",
    InvalidRequest => "INVALID_REQUEST",
    UnsupportedMediaType => "UNSUPPORTED_MEDIA_TYPE",
    ToolUnavailable => "TOOL_UNAVAILABLE",
    Unauthenticated => "UNAUTHENTICATED",
    Forbidden => "FORBIDDEN",
    InvalidCredentials => "INVALID_CREDENTIALS",
    UserNotFound => "USER_NOT_FOUND",
    SessionNotFound => "SESSION_NOT_FOUND",
    SessionUnavailable => "SESSION_UNAVAILABLE",
    PlaylistNotFound => "PLAYLIST_NOT_FOUND",
    PreferenceNotFound => "PREFERENCE_NOT_FOUND",
    SessionInUse => "SESSION_IN_USE",
    LastAdmin => "LAST_ADMIN",
    CSRFInvalid => "CSRF_INVALID",
    RateLimited => "RATE_LIMITED",
    SetupRequired => "SETUP_REQUIRED",
    SetupCompleted => "SETUP_COMPLETED",
    ShuttingDown => "SHUTTING_DOWN",
    StorageUnavailable => "STORAGE_UNAVAILABLE",
    StorageGuardMismatch => "STORAGE_GUARD_MISMATCH",
    StorageReadOnly => "STORAGE_READ_ONLY",
    StorageLowSpace => "STORAGE_LOW_SPACE",
    StagingLowSpace => "STAGING_LOW_SPACE",
    MediaVerifyFailed => "MEDIA_VERIFY_FAILED",
    SessionAuthFailed => "SESSION_AUTH_FAILED",
    SessionBotChallenge => "SESSION_BOT_CHALLENGE",
    SessionRateLimited => "SESSION_RATE_LIMITED",
    Internal => "INTERNAL_ERROR",
    SyncCursorExpired => "SYNC_CURSOR_EXPIRED",
    SetupTokenInvalid => "SETUP_TOKEN_INVALID",
    SetupTokenUnavailable => "SETUP_TOKEN_UNAVAILABLE",
    TrackTimeout => "TRACK_TIMEOUT",
    UnsupportedMediaFormat => "UNSUPPORTED_MEDIA_FORMAT",
    TransferBudgetExceeded => "TRANSFER_BUDGET_EXCEEDED",
    ToolExtractionBroken => "TOOL_EXTRACTION_BROKEN",
    ExtractionFailing => "EXTRACTION_FAILING",
}

impl Code {
    pub fn status(self) -> StatusCode {
        use Code::*;
        match self {
            InvalidRequest => StatusCode::BAD_REQUEST,
            UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ArtistNotFound | ReleaseNotFound | TrackNotFound | JobNotFound
            | SubscriptionNotFound | ProviderNotFound | FileNotFound | UserNotFound
            | SessionNotFound | PlaylistNotFound | PreferenceNotFound => StatusCode::NOT_FOUND,
            UnsupportedMediaFormat
            | TransferBudgetExceeded
            | MediaAgeRestricted
            | MediaPremiumRequired
            | MediaUnavailable
            | MatchFailed
            | MediaVerifyFailed => StatusCode::UNPROCESSABLE_ENTITY,
            SyncCursorExpired => StatusCode::GONE,
            Unauthenticated | InvalidCredentials => StatusCode::UNAUTHORIZED,
            Forbidden | CSRFInvalid | SetupTokenInvalid => StatusCode::FORBIDDEN,
            AlreadyExists | LastAdmin | SetupCompleted | PathConflict | Conflict | SessionInUse
            | JobCancelled | JobLimitReached => StatusCode::CONFLICT,
            SetupRequired => StatusCode::PRECONDITION_REQUIRED,
            ProviderRateLimited | RateLimited | SessionRateLimited => StatusCode::TOO_MANY_REQUESTS,
            SessionUnavailable | SetupTokenUnavailable | ShuttingDown => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            ProviderUnavailable | ToolUnavailable | StorageUnavailable | StorageGuardMismatch
            | StorageReadOnly | SessionAuthFailed | SessionBotChallenge | ToolExtractionBroken
            | ExtractionFailing => StatusCode::BAD_GATEWAY,
            StorageLowSpace | StagingLowSpace => StatusCode::INSUFFICIENT_STORAGE,
            TrackTimeout => StatusCode::GATEWAY_TIMEOUT,
            Internal | DownloadFailed | InvalidAudio | TaggingFailed => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    pub fn scope(self) -> Scope {
        use Code::*;
        match self {
            SessionAuthFailed | SessionBotChallenge | SessionRateLimited | SessionUnavailable => {
                Scope::Session
            }
            ProviderRateLimited | ProviderUnavailable | ProviderNotFound => Scope::Provider,
            StorageUnavailable | StorageGuardMismatch | StorageReadOnly | StorageLowSpace
            | StagingLowSpace | ToolUnavailable | ToolExtractionBroken | ExtractionFailing
            | ShuttingDown | Internal => Scope::Infrastructure,
            _ => Scope::Candidate,
        }
    }
    pub fn retryable(self) -> bool {
        use Code::*;
        matches!(
            self,
            ProviderUnavailable
                | ProviderRateLimited
                | DownloadFailed
                | MediaVerifyFailed
                | TrackTimeout
                | SessionRateLimited
                | SessionBotChallenge
                | SessionAuthFailed
                | SessionUnavailable
        )
    }
    pub fn allows_candidate_fallback(self) -> bool {
        self.scope() == Scope::Candidate
    }
    pub fn stops_candidate_fanout(self) -> bool {
        matches!(self.scope(), Scope::Session | Scope::Provider)
    }
    pub fn consumes_job_retry(self) -> bool {
        !self.is_session_wait() && self.scope() != Scope::Infrastructure
    }
    pub fn is_session_wait(self) -> bool {
        self == Self::SessionUnavailable
    }
    pub fn is_storage_wait(self) -> bool {
        matches!(
            self,
            Self::StorageUnavailable | Self::StorageGuardMismatch | Self::StorageReadOnly
        )
    }
    pub fn is_space_wait(self) -> bool {
        matches!(self, Self::StorageLowSpace | Self::StagingLowSpace)
    }
}

#[derive(Debug)]
pub struct AppError {
    pub code: Code,
    pub message: String,
    cause: Option<Box<dyn Error + Send + Sync>>,
    delay: Duration,
}

impl AppError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
            delay: Duration::ZERO,
        }
    }
    pub fn with_cause(mut self, cause: impl Error + Send + Sync + 'static) -> Self {
        self.cause = Some(Box::new(cause));
        self
    }
    pub fn with_retry_after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
    pub fn retry_after(&self) -> Option<Duration> {
        let mut current: Option<&(dyn Error + 'static)> = Some(self);
        while let Some(err) = current {
            if let Some(app) = err.downcast_ref::<Self>()
                && !app.delay.is_zero()
            {
                return Some(app.delay);
            }
            current = err.source();
        }
        None
    }
    pub fn public<'a>(err: &'a (dyn Error + 'static)) -> (Code, &'a str) {
        let mut current = Some(err);
        while let Some(e) = current {
            if let Some(app) = e.downcast_ref::<Self>() {
                return (app.code, &app.message);
            }
            current = e.source();
        }
        (Code::Internal, "An unexpected internal error occurred.")
    }
}
impl Error for AppError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause.as_deref().map(|e| e as _)
    }
}
impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)?;
        if let Some(cause) = &self.cause {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        Self::new(Code::Internal, "An unexpected internal error occurred.").with_cause(error)
    }
}

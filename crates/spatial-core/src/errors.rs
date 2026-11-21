use std::error::Error;
use std::fmt;

use crate::types::WindowSurfaceId;

/// Errors returned by OS window texture capture backends (`WindowCaptureProvider`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    WindowNotFound(WindowSurfaceId),
    BackendUnsupported(String),
    SharedHandleFailed(String),
    AccessDenied(String),
    Internal(String),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowNotFound(id) => write!(f, "capture target window not found: {id}"),
            Self::BackendUnsupported(msg) => write!(f, "capture backend unsupported: {msg}"),
            Self::SharedHandleFailed(msg) => write!(f, "shared GPU handle creation failed: {msg}"),
            Self::AccessDenied(msg) => write!(f, "capture access denied: {msg}"),
            Self::Internal(msg) => write!(f, "capture internal error: {msg}"),
        }
    }
}

impl Error for CaptureError {}

/// Errors returned by OS window lifecycle or input forwarding backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    WindowNotFound(WindowSurfaceId),
    PermissionDenied(String),
    UnsupportedOperation(String),
    InputRoutingFailed(String),
    Internal(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowNotFound(id) => write!(f, "platform window not found: {id}"),
            Self::PermissionDenied(msg) => write!(f, "platform permission denied: {msg}"),
            Self::UnsupportedOperation(msg) => write!(f, "unsupported platform operation: {msg}"),
            Self::InputRoutingFailed(msg) => write!(f, "OS input routing failed: {msg}"),
            Self::Internal(msg) => write!(f, "platform internal error: {msg}"),
        }
    }
}

impl Error for PlatformError {}

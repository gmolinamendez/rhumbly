//! Outcome classification and query timing for a single supported attempt.
use crate::{Budget, Output, Query, RunFailure, Support, Tool, summary::Status};
use std::time::{Duration, Instant};

pub(crate) struct Attempt {
    pub(crate) status: Status,
    pub(crate) detail: Option<String>,
    pub(crate) elapsed: Option<Duration>,
    pub(crate) output: Option<Output>,
}

impl Attempt {
    pub(crate) fn unsupported(reason: &str) -> Self {
        Self {
            status: Status::Unsupported,
            detail: Some(reason.to_owned()),
            elapsed: None,
            output: None,
        }
    }

    pub(crate) fn failure(error: &RunFailure, elapsed: Option<Duration>) -> Self {
        Self {
            status: failure_status(error),
            detail: Some(error.to_string()),
            elapsed,
            output: None,
        }
    }
}

pub(crate) fn attempt(tool: &impl Tool, query: &Query, budget: Budget) -> Attempt {
    if let Support::Unsupported(reason) = tool.supports(query.kind) {
        return Attempt::unsupported(reason);
    }
    let start = Instant::now();
    let result = tool.run(query, budget);
    let duration = start.elapsed();
    let elapsed = Some(duration);
    match result {
        Ok(output) if duration < budget.timeout => Attempt {
            status: Status::Ok,
            detail: None,
            elapsed,
            output: Some(output),
        },
        Ok(_) => Attempt::failure(&RunFailure::Timeout, elapsed),
        Err(error) => Attempt::failure(&error, elapsed),
    }
}

pub(crate) fn failure_status(error: &RunFailure) -> Status {
    match error {
        RunFailure::Timeout => Status::Timeout,
        RunFailure::Crash(_) => Status::Crash,
        RunFailure::Error(_) => Status::Error,
    }
}

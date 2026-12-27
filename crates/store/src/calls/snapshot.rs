use super::CallSnapshot;
use crate::{
    Store, StoreError,
    deadline::Watchdog,
    extraction::bound_json_array,
    read::{published, read_files},
    symbols::coverage,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

impl Store {
    /// Pins one generation for the callback's call and definition lookups.
    ///
    /// A statement still running when `timeout` has passed since the call began is
    /// interrupted and fails with [`StoreError::Interrupted`]. Statements that ran
    /// before the deadline keep their results.
    pub fn read_calls<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        self.read_calls_inner(current_extractor_ids, timeout, None, read)
    }

    /// Like `read_calls`, with metadata only when the published file count exceeds `file_cap`.
    pub fn read_calls_bounded<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        file_cap: u64,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        self.read_calls_inner(current_extractor_ids, timeout, Some(file_cap), read)
    }

    /// Pins a snapshot for export, bounding SQLite work even during snapshot setup.
    pub fn read_export<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        self.read_call_snapshot(current_extractor_ids, timeout, true, read)
    }

    /// Like `read_calls`, with the SQLite watchdog also active while pinning metadata and coverage.
    pub fn read_calls_with_deadline<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        self.read_call_snapshot(current_extractor_ids, timeout, true, read)
    }

    fn read_call_snapshot<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        bound_setup: bool,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let started = Instant::now();
        let setup_watchdog = bound_setup
            .then(|| Watchdog::start(&self.connection, timeout))
            .transpose()?;
        let transaction = self.connection.transaction()?;
        let Some(generation) = published(&transaction)? else {
            return Ok(None);
        };
        let check_setup = || {
            if bound_setup && started.elapsed() >= timeout {
                return Err(StoreError::Interrupted);
            }
            Ok(())
        };
        check_setup()?;
        let files = read_files(&transaction, generation.id, generation.file_count)?;
        check_setup()?;
        let extractors = bound_json_array(&transaction, current_extractor_ids)?;
        let coverage = coverage(&transaction, generation.id, &files, &extractors)?;
        let watchdog = match setup_watchdog {
            Some(watchdog) => watchdog,
            None => Watchdog::start(&transaction, timeout.saturating_sub(started.elapsed()))?,
        };
        let result = read(&CallSnapshot {
            generation,
            files,
            coverage,
            connection: &transaction,
            extractors,
            deadline: started.checked_add(timeout),
        });
        drop(watchdog);
        let result = result?;
        transaction.commit()?;
        Ok(Some(result))
    }

    fn read_calls_inner<T>(
        &mut self,
        current_extractor_ids: &[&str],
        timeout: Duration,
        file_cap: Option<u64>,
        read: impl FnOnce(&CallSnapshot<'_>) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        if timeout.is_zero() && file_cap.is_some() {
            return Err(StoreError::Interrupted);
        }
        let started = Instant::now();
        let transaction = self.connection.transaction()?;
        let start_watchdog =
            || Watchdog::start(&transaction, timeout.saturating_sub(started.elapsed()));
        // Architecture bounds snapshot preparation too. Point lookups retain their coverage
        // envelope when their lookup deadline has already elapsed.
        let watchdog = file_cap.map(|_| start_watchdog()).transpose()?;
        let Some(generation) = published(&transaction)? else {
            return Ok(None);
        };
        let extractors = bound_json_array(&transaction, current_extractor_ids)?;
        let (files, coverage) = if file_cap.is_none_or(|cap| generation.file_count <= cap) {
            let files = read_files(&transaction, generation.id, generation.file_count)?;
            let coverage = coverage(&transaction, generation.id, &files, &extractors)?;
            (files, coverage)
        } else {
            (Vec::new(), BTreeMap::new())
        };
        let watchdog = match watchdog {
            Some(watchdog) => watchdog,
            None => start_watchdog()?,
        };
        let result = read(&CallSnapshot {
            generation,
            files,
            coverage,
            connection: &transaction,
            extractors,
            deadline: started.checked_add(timeout),
        });
        drop(watchdog);
        let result = result?;
        transaction.commit()?;
        Ok(Some(result))
    }
}

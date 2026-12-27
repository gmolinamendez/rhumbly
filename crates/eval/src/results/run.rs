//! The evaluation loop: indexes each source once and records every tool attempt.
use super::{ToolName, record};
use crate::{
    Budget, EvalError, Query, Ripgrep, RunFailure, Tool,
    attempt::{Attempt, attempt, failure_status},
    fixture::Fixture,
    rhumbly::{Rhumbly, Scope},
    source::Source,
    summary::{IndexTime, Observation, Status},
    truth::CallerTruth,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

pub(super) struct Run<'a> {
    pub(super) budget: Budget,
    pub(super) out: &'a Path,
    pub(super) caller_truth: CallerTruth,
    pub(super) tools: BTreeSet<ToolName>,
    pub(super) observations: Vec<Observation>,
    pub(super) index_times: Vec<IndexTime>,
    pub(super) scope: Scope,
}

impl Run<'_> {
    pub(super) fn evaluate(
        &mut self,
        root: &Path,
        queries: &[Query],
        mut ripgrep: Option<&mut Ripgrep>,
    ) -> Result<(), EvalError> {
        let mut fixtures = BTreeMap::<_, Vec<_>>::new();
        for query in queries {
            if let Some(name) = query.fixture.as_deref() {
                fixtures.entry(name).or_default().push(query);
            } else {
                for tool in ToolName::ALL {
                    if !self.tools.contains(&tool) {
                        continue;
                    }
                    let attempt = Attempt::unsupported(
                        "repository execution is outside the development fixture suite",
                    );
                    self.record(
                        tool.label(),
                        query,
                        BTreeSet::from(["unknown"]),
                        &[],
                        attempt,
                    )?;
                }
            }
        }
        for (name, queries) in fixtures {
            let fixture = Fixture::snapshot(root, name)?;
            self.evaluate_source(&fixture, name, queries.into_iter(), ripgrep.as_deref_mut())?;
        }
        Ok(())
    }

    pub(super) fn evaluate_source<'a>(
        &mut self,
        source: &impl Source,
        name: &str,
        queries: impl Iterator<Item = &'a Query> + Clone,
        mut ripgrep: Option<&mut Ripgrep>,
    ) -> Result<(), EvalError> {
        let labeled = queries
            .clone()
            .map(|query| self.caller_truth.apply(query, source.truth(query)?))
            .collect::<Result<Vec<_>, _>>()?;
        let rhumbly = Rhumbly(source.root());
        if let Some(ripgrep) = ripgrep.as_mut() {
            ripgrep.set_root(source.root());
        }
        let setup = self
            .tools
            .contains(&ToolName::Rhumbly)
            .then(|| self.index(name, &rhumbly));
        for (query, truth) in queries.zip(labeled) {
            let languages = source.languages(query);
            if let Some(setup) = &setup {
                let attempt = match setup {
                    Ok(()) => attempt(&rhumbly, query, self.budget),
                    Err(error) => Attempt::failure(error, None),
                };
                self.record(rhumbly.name(), query, languages.clone(), &truth, attempt)?;
            }
            if let Some(ripgrep) = ripgrep.as_deref() {
                let attempt = attempt(ripgrep, query, self.budget);
                self.record(ripgrep.name(), query, languages, &truth, attempt)?;
            }
        }
        Ok(())
    }

    fn index(&mut self, fixture: &str, rhumbly: &Rhumbly<'_>) -> Result<(), RunFailure> {
        let warm = self.scope == Scope::Corpus && rhumbly.has_generation();
        let start = Instant::now();
        let result = rhumbly.index(self.scope);
        self.index_times.push(IndexTime {
            fixture: fixture.into(),
            warm,
            elapsed_seconds: start.elapsed().as_secs_f64(),
            status: result.as_ref().err().map_or(Status::Ok, failure_status),
        });
        result
    }

    fn record(
        &mut self,
        tool: &'static str,
        query: &Query,
        languages: BTreeSet<&'static str>,
        truth: &[crate::Span],
        attempt: Attempt,
    ) -> Result<(), EvalError> {
        self.observations.push(record::write(
            self.out, tool, query, languages, truth, attempt,
        )?);
        Ok(())
    }
}

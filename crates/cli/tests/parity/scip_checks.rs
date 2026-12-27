use super::{
    config::Capability,
    runner::{Fixture, json},
};
use anyhow::{Result, bail, ensure};
use std::process::Output;

#[path = "scip_validation.rs"]
mod validation;
use validation::validate;

pub fn run(row: &Capability, fixture: &Fixture) -> Result<(Output, Result<()>)> {
    if row.id == "graph.query_graph" {
        return super::checks::run(row, fixture);
    }
    let expected = &fixture.expected;
    let (command, selector) = match row.id.as_str() {
        // The indexed symbol report carries structural provenance. A SCIP callee
        // target carries the verified link to that grounded definition.
        "rhumbly.verified_definition" | "rhumbly.verified_callees" => ("callees", &expected.caller),
        "rhumbly.verified_refs" => ("refs", &expected.symbol),
        "rhumbly.verified_callers" => ("callers", &expected.symbol),
        _ => bail!("no SCIP parity probe for {}", row.id),
    };
    ensure!(
        row.rhumbly == command,
        "catalog command for {} must be {command}",
        row.id
    );
    let output = fixture.rhumbly().args([command, selector]).output()?;
    let verdict =
        json(&output).and_then(|report| validate(&row.id, expected, &fixture.source, &report));
    Ok((output, verdict))
}

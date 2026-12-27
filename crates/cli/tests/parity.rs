#![forbid(unsafe_code)]

#[path = "parity/checks.rs"]
mod checks;
#[path = "parity/config.rs"]
mod config;
#[path = "parity/report.rs"]
mod report;
#[path = "parity/runner.rs"]
mod runner;
#[path = "parity/scip_checks.rs"]
mod scip_checks;
#[path = "parity/scip_setup.rs"]
mod scip_setup;

use anyhow::Result;
use config::{Baseline, Inventory, LANGUAGES, load};
use report::Cell;
use runner::Fixture;
use std::{collections::BTreeMap, env, fs, path::Path};

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = root.join("eval/parity");
    let inventory: Inventory = load(&data.join("capabilities.toml"))?;
    inventory.validate()?;
    let baseline: Baseline = load(&data.join("baseline.toml"))?;
    baseline.validate(&inventory)?;

    let mut matrix = inventory
        .capabilities
        .iter()
        .map(|_| Vec::new())
        .collect::<Vec<_>>();
    for language in LANGUAGES {
        let fixture = Fixture::new(&root, language)?;
        let mut scip = BTreeMap::new();
        for (row, cells) in inventory.capabilities.iter().zip(&mut matrix) {
            cells.push(Cell::measure(row, &fixture, &mut scip)?);
        }
    }

    let markdown = report::render(&inventory, &matrix);
    print!("{markdown}");
    if env::var("RHUMBLY_PARITY_WRITE").as_deref() == Ok("1") {
        fs::write(data.join("matrix.md"), markdown)?;
    }
    report::check_regressions(&inventory, &baseline, &matrix)
}

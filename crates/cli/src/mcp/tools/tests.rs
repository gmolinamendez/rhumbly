#![allow(clippy::expect_used)]

use super::{
    TOOLS,
    arg::{Kind, possible_values},
    command_definition,
};
use crate::Cli;
use clap::CommandFactory;

#[test]
fn every_tool_argument_exists_in_the_clap_definition() {
    let cli = Cli::command();
    for tool in &TOOLS {
        let command = command_definition(&cli, tool.name);
        assert!(command.is_some(), "no subcommand `{}`", tool.name);
        for argument in tool.arguments() {
            let found = argument.clap_argument(command);
            assert!(
                found.is_some(),
                "tool `{}` argument `{}` has no clap id `{}`",
                tool.name,
                argument.name,
                argument.id
            );
            if matches!(argument.kind, Kind::Choice | Kind::Choices) {
                assert!(
                    !possible_values(found).is_empty(),
                    "tool `{}` argument `{}` has no enum values",
                    tool.name,
                    argument.name
                );
            }
        }
    }
}

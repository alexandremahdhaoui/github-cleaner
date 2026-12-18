use std::io::IsTerminal;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use ghc_core::controller::{Cleaner, Planner, Scanner};
use ghc_core::types::Policy;

use super::plan_text::render_plan_text;
use super::scan_text::render_scan_text;
use super::tui_driver;

#[derive(Parser)]
#[command(
    name = "ghc",
    version,
    about = "See what fills your GitHub account. Clean old releases, images, caches and artifacts through a plan with guards."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "Show what uses storage in every repo of your GitHub account")]
    Scan,
    #[command(
        about = "Build a cleanup plan from the rules of the config, then delete what you select and confirm"
    )]
    Clean {
        #[arg(long, help = "Print the plan and delete nothing")]
        dry_run: bool,
        #[arg(
            long,
            value_name = "FILE",
            help = "Use this saved plan file and run no new scan"
        )]
        plan: Option<String>,
    },
}

pub struct CliDriver {
    scanner: Arc<dyn Scanner>,
    planner: Arc<dyn Planner>,
    cleaner: Arc<dyn Cleaner>,
    policy: Policy,
    log_path: String,
}

impl CliDriver {
    pub fn new(
        scanner: Arc<dyn Scanner>,
        planner: Arc<dyn Planner>,
        cleaner: Arc<dyn Cleaner>,
        policy: Policy,
        log_path: String,
    ) -> Self {
        Self {
            scanner,
            planner,
            cleaner,
            policy,
            log_path,
        }
    }

    fn print_plan(&self, plan_path: Option<&str>) -> Result<()> {
        let saved = match plan_path {
            Some(path) => self
                .planner
                .load_plan(path)
                .context("loading the plan file")?,
            None => {
                let snapshot = self.scanner.scan().context("scanning GitHub")?;
                for failure in &snapshot.failures {
                    println!(
                        "Could not read, so nothing there is planned: {}\n",
                        failure.reason
                    );
                }
                self.planner
                    .plan(&snapshot)
                    .context("building the cleanup plan")?
            }
        };
        print!("{}", render_plan_text(&saved.plan, &self.policy));
        println!("\nPlan file: {}", saved.path);
        Ok(())
    }

    pub fn run(&self, cli: Cli) -> Result<()> {
        let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        match cli.command {
            Command::Scan if interactive => tui_driver::run_scan(self.scanner.as_ref()),
            Command::Scan => {
                let snapshot = self.scanner.scan().context("scanning GitHub")?;
                print!("{}", render_scan_text(&snapshot));
                Ok(())
            }
            Command::Clean {
                dry_run: true,
                plan,
            } => self.print_plan(plan.as_deref()),
            Command::Clean { .. } if !interactive => {
                bail!("ghc clean deletes only from a terminal, where you select and confirm. Run ghc clean --dry-run to print the plan")
            }
            Command::Clean { plan, .. } => tui_driver::run_clean(
                self.scanner.as_ref(),
                self.planner.as_ref(),
                self.cleaner.as_ref(),
                &self.policy,
                &self.log_path,
                plan.as_deref(),
            ),
        }
    }
}

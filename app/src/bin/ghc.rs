// Copyright 2026 Alexandre Mahdhaoui
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use ghc_app::adapter::delete_log_adapter::{state_dir, DeleteLogAdapter};
use ghc_app::adapter::gh_token_adapter::gh_token;
use ghc_app::adapter::octocrab_adapter::OctocrabAdapter;
use ghc_app::adapter::pin_file_adapter::PinFileAdapter;
use ghc_app::adapter::policy_file_adapter::{config_path, load_config};
use ghc_app::adapter::registry_adapter::RegistryAdapter;
use ghc_app::adapter::snapshot_file_adapter::SnapshotFileAdapter;
use ghc_app::adapter::system_clock::SystemClock;
use ghc_app::driver::cli_driver::{Cli, CliDriver};
use ghc_core::controller::{
    CleanController, GuardController, PlaceReader, PlanController, ScanController,
};
use ghc_core::port::{Clock, ImageRegistry, Inventory, PinSource, Remover, SnapshotStore};

const SCAN_WORKERS: usize = 12;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match build_driver().and_then(|driver| driver.run(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ghc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn build_driver() -> Result<CliDriver> {
    let home = PathBuf::from(std::env::var("HOME").context("reading HOME")?);
    let config = load_config(&config_path(&home))?;

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .context("starting the async runtime")?,
    );
    let github = Arc::new(OctocrabAdapter::connect(runtime.clone(), gh_token()?)?);
    let registry: Arc<dyn ImageRegistry> = Arc::new(RegistryAdapter::connect(
        runtime,
        github.account_name().to_string(),
    )?);
    let remover: Arc<dyn Remover> = github.clone();
    let inventory: Arc<dyn Inventory> = github;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let state = state_dir(&home);
    let store: Arc<dyn SnapshotStore> = Arc::new(SnapshotFileAdapter::new(&state));
    let pins: Arc<dyn PinSource> = Arc::new(PinFileAdapter::new(config.pin_files));
    let log = DeleteLogAdapter::new(&state);
    let log_path = log.path().display().to_string();

    let reader = Arc::new(PlaceReader::new(inventory.clone(), registry));
    let scanner = Arc::new(ScanController::new(
        inventory.clone(),
        reader.clone(),
        store.clone(),
        clock.clone(),
        SCAN_WORKERS,
    ));
    let guard = Arc::new(GuardController::new(config.policy.clone()));
    let planner = Arc::new(PlanController::new(
        guard.clone(),
        pins.clone(),
        store,
        clock.clone(),
    ));
    let cleaner = Arc::new(CleanController::new(
        inventory,
        reader,
        guard,
        pins,
        remover,
        Arc::new(log),
        clock,
    ));
    Ok(CliDriver::new(
        scanner,
        planner,
        cleaner,
        config.policy,
        log_path,
    ))
}

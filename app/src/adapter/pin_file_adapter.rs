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

use anyhow::Context;
use ghc_core::port::{PinSource, PortError};
use ghc_core::types::PinText;

pub struct PinFileAdapter {
    files: Vec<PathBuf>,
}

impl PinFileAdapter {
    pub fn new(files: Vec<PathBuf>) -> Self {
        Self { files }
    }
}

impl PinSource for PinFileAdapter {
    fn pin_texts(&self) -> Result<Vec<PinText>, PortError> {
        let mut pins = Vec::with_capacity(self.files.len());
        for file in &self.files {
            let text = std::fs::read_to_string(file)
                .with_context(|| format!("reading the pin file {}", file.display()))?;
            pins.push(PinText {
                source: file.display().to_string(),
                text,
            });
        }
        Ok(pins)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::test_dir::TestDir;

    #[test]
    fn every_declared_pin_file_is_read_whole() {
        let dir = TestDir::new("pins");
        let factory = dir.write("forge-factory.yaml", "forge: v0.50.10\n");
        let image = dir.write(".forge/toolchain-image", "ghcr.io/octo/forge:v0.45.38\n");
        let pins = PinFileAdapter::new(vec![factory.clone(), image])
            .pin_texts()
            .unwrap();
        assert_eq!(pins.len(), 2);
        assert_eq!(pins[0].source, factory.display().to_string());
        assert_eq!(pins[1].text, "ghcr.io/octo/forge:v0.45.38\n");
    }

    #[test]
    fn a_pin_file_that_is_gone_is_an_error_and_never_an_empty_pin_list() {
        let dir = TestDir::new("pins-gone");
        let gone = dir.path().join("gone.yaml");
        let error = PinFileAdapter::new(vec![gone]).pin_texts().unwrap_err();
        assert!(error.to_string().contains("reading the pin file"));
        assert!(error.to_string().contains("gone.yaml"));
    }
}

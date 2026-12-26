//! `govee-ctl <config.yaml> board ...`

use std::path::Path;

use anyhow::{Result, bail};
use govee_ctl::Config;
use govee_ctl::board::{Credentials, setup_from, write_nvs_input};

const USAGE: &str = "usage: govee-ctl <config.yaml> board setup [folder]";

pub fn run(cfg: &Config, args: &[String]) -> Result<()> {
    match args {
        [cmd] if cmd == "setup" => setup(cfg, None),
        [cmd, dir] if cmd == "setup" => setup(cfg, Some(Path::new(dir))),
        _ => bail!(USAGE),
    }
}

/// Complete the credentials file, check that a board could be set up from it
/// and, with `dir`, write the input for its storage there.
fn setup(cfg: &Config, dir: Option<&Path>) -> Result<()> {
    let file = &cfg.board()?.credentials_file;
    let credentials = Credentials::create_or_complete(file)?;
    let setup = setup_from(cfg, &credentials)?;
    if let Some(dir) = dir {
        write_nvs_input(&setup, dir)?;
    }
    println!("{} is complete", file.display());
    Ok(())
}

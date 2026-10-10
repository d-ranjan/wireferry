//! Makes the update key (see docs/updates.md):
//!
//! ```text
//! cargo run --bin update-key -- <file for the secret half> [--replace]
//! ```
//!
//! The public half goes into `src/update/master.pub`, which is built into
//! LANShare; the secret half into the given file, for the update master
//! (`lanshare.exe --update-master <file>`). An existing key is only replaced
//! with `--replace`: every PC then needs a build with the new key installed
//! by hand.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lanshare::update::{self, to_hex};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let replace = args.iter().any(|a| a == "--replace");
    let files: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let [secret_file] = files.as_slice() else {
        eprintln!("usage: cargo run --bin update-key -- <file for the secret half> [--replace]");
        return ExitCode::FAILURE;
    };
    match make(Path::new(secret_file), replace) {
        Ok(public_file) => {
            println!("The update key is made.");
            println!("  Public half: {}", public_file.display());
            println!("  Secret half: {secret_file}");
            println!();
            println!("Keep the secret half off the network, with a copy somewhere safe:");
            println!("whoever has it can publish updates for every PC.");
            println!("Build LANShare, then on the update master run:");
            println!("  lanshare.exe --update-master {secret_file}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn make(secret_file: &Path, replace: bool) -> Result<PathBuf, String> {
    let public_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/update/master.pub");
    if update::master_key().is_some() && !replace {
        return Err(format!(
            "{} already holds an update key. Replacing it means installing the next \
             LANShare by hand on every PC; to do that anyway, add --replace.",
            public_file.display()
        ));
    }
    if secret_file.exists() {
        return Err(format!("{} already exists.", secret_file.display()));
    }
    let key = update::generate_key();
    std::fs::write(secret_file, format!("{}\n", to_hex(&key.to_bytes())))
        .map_err(|e| format!("Couldn't write {}: {e}", secret_file.display()))?;
    let public = format!(
        "# The public half of the update key (docs/updates.md).\n\
         # Made by: cargo run --bin update-key -- <file for the secret half>\n\
         {}\n",
        to_hex(key.verifying_key().as_bytes())
    );
    std::fs::write(&public_file, public)
        .map_err(|e| format!("Couldn't write {}: {e}", public_file.display()))?;
    Ok(public_file)
}

//! `encryption_key` task — generate, validate, and inspect the
//! column-level data encryption key ([`crate::compliance::data_encryption`]).
//!
//! Strictly separate from `integrity_key` (`WORKER_INTEGRITY_MAC_KEY`).
//! Manages `WORKER_DATA_ENCRYPTION_KEY` / `WORKER_DATA_ENCRYPTION_KEY_FILE`:
//!
//! ```text
//! # generate a fresh 32-byte key (hex on stdout, nothing else)
//! cargo run -- task encryption_key
//! cargo run -- task encryption_key op:generate
//!
//! # write it to a secrets file, mode 0600 (never overwrites existing file)
//! cargo run -- task encryption_key op:generate out:/run/secrets/worker-data.key
//!
//! # inspect whether a candidate key meets strength rules
//! cargo run -- task encryption_key op:check key:0123456789abcdef...
//!
//! # report active key status and protected fields (never prints key material)
//! cargo run -- task encryption_key op:status
//! ```

use axa::prelude::*;

use crate::compliance::data_encryption;
use crate::compliance::mac::{assess_key_hex, generate_key, write_key_file};
use crate::tasks::integrity_key::{KeyCommand, parse};

/// The `encryption_key` CLI task.
pub struct EncryptionKey;

#[async_trait]
impl Task for EncryptionKey {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "encryption_key".to_string(),
            detail: "Generate, check, or report the column data encryption key".to_string(),
        }
    }

    async fn run(&self, _ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let command = parse(&vars.cli).map_err(|e| Error::string(&e))?;
        match command {
            KeyCommand::Generate { out } => {
                let key = generate_key().map_err(|e| Error::string(&e))?;
                match out {
                    None => println!("{key}"),
                    Some(path) => {
                        write_key_file(&path, &key).map_err(|e| Error::string(&e))?;
                        println!("wrote column data encryption key to {path} (mode 0600)");
                    }
                }
            }
            KeyCommand::Check { key } => {
                let assessment = assess_key_hex(&key);
                println!("{}", assessment.describe());
                if !assessment.is_usable() {
                    return Err(Error::string(&assessment.describe()));
                }
            }
            KeyCommand::Status => {
                let posture = data_encryption::posture();
                println!("{}", serde_json::to_string_pretty(&posture)?);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_delegates_cleanly_to_key_command_rules() {
        let empty = std::collections::BTreeMap::new();
        assert_eq!(parse(&empty), Ok(KeyCommand::Generate { out: None }));

        let mut status = std::collections::BTreeMap::new();
        status.insert("op".to_string(), "status".to_string());
        assert_eq!(parse(&status), Ok(KeyCommand::Status));
    }
}

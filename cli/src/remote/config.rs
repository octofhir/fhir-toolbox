// SPDX-License-Identifier: Apache-2.0
// Copyright 2025-2026 Alexander Streltsov
// Adapted for Toolbox from octofhir/server-rs 6d3789b, crates/octofhir-cli.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use toml_edit::DocumentMut;

use super::auth::StoredCredentials;
use super::client::Base;
use super::{ConfigCommands, OutputFormat};

pub struct Profile {
    pub name: String,
    dir: PathBuf,
}

fn check_path(path: &Path, directory: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(info) => {
            ensure!(
                if directory {
                    info.is_dir()
                } else {
                    info.is_file()
                },
                "Expected a regular OctoFHIR profile path, without symlinks"
            );
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

impl Profile {
    pub fn new(name: String) -> Result<Self> {
        ensure!(
            !name.is_empty()
                && !matches!(name.as_str(), "." | "..")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
            "Use letters, numbers, hyphens, underscores or dots in profile names"
        );
        let dir = dirs::home_dir()
            .context("Cannot determine home directory")?
            .join(".octofhir");
        check_path(&dir, true)?;
        Ok(Self { name, dir })
    }

    fn credentials_path(&self) -> PathBuf {
        self.dir.join(format!("credentials.{}.json", self.name))
    }

    fn save(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        if !check_path(&self.dir, true)? {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&self.dir)?;
        }
        check_path(path, false)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }

    pub fn credentials(&self) -> Result<Option<StoredCredentials>> {
        let path = self.credentials_path();
        if !check_path(&path, false)? {
            return Ok(None);
        }
        let content = fs::read(path)?;
        serde_json::from_slice(&content)
            .map(Some)
            .map_err(|_| anyhow::anyhow!("Invalid credentials file"))
    }

    pub fn login(&self, creds: &StoredCredentials) -> Result<()> {
        self.save(&self.credentials_path(), &serde_json::to_vec_pretty(creds)?)
    }

    pub fn logout(&self) -> Result<()> {
        let path = self.credentials_path();
        if check_path(&path, false)? {
            fs::remove_file(path)?;
        }
        eprintln!("Logged out of profile {}", self.name);
        Ok(())
    }

    fn config(&self) -> Result<DocumentMut> {
        let path = self.dir.join("config.toml");
        if !check_path(&path, false)? {
            return Ok(DocumentMut::new());
        }
        let doc = fs::read_to_string(path)?
            .parse::<DocumentMut>()
            .map_err(|_| anyhow::anyhow!("Invalid OctoFHIR config.toml"))?;
        if let Some(entry) = doc.get(&self.name) {
            ensure!(
                entry.is_table_like(),
                "Expected a table for the selected profile"
            );
            ensure!(
                entry.get("server").is_none_or(|v| v.is_str()),
                "Expected a string for server"
            );
        }
        Ok(doc)
    }

    pub fn configured_base(&self) -> Result<Option<Base>> {
        self.config()?
            .get(&self.name)
            .and_then(|v| v.get("server"))
            .and_then(|v| v.as_str())
            .map(Base::parse)
            .transpose()
    }

    pub fn resolve(&self, server: Option<&str>) -> Result<Base> {
        if let Some(url) = server {
            return Base::parse(url);
        }
        if let Some(base) = self.configured_base()? {
            return Ok(base);
        }
        self.credentials()?
            .context("No server configured. Use --server, OCTOFHIR_URL or config set server")?
            .base()
    }

    pub fn format(&self, explicit: Option<&str>) -> Result<OutputFormat> {
        if let Some(value) = explicit {
            return OutputFormat::from_str(value, false)
                .map_err(|_| anyhow::anyhow!("Expected json, yaml or table"));
        }
        let doc = self.config()?;
        let Some(value) = doc.get(&self.name).and_then(|v| v.get("format")) else {
            return Ok(OutputFormat::Json);
        };
        let hint = "Invalid configured format. Use config set format json, yaml or table";
        OutputFormat::from_str(value.as_str().context(hint)?, false)
            .map_err(|_| anyhow::anyhow!(hint))
    }

    pub fn configure(&self, command: ConfigCommands) -> Result<()> {
        let mut doc = self.config()?;
        match command {
            ConfigCommands::Show => {
                let server = self.configured_base()?;
                let format = doc
                    .get(&self.name)
                    .and_then(|v| v.get("format"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("json");
                OutputFormat::from_str(format, false)
                    .map_err(|_| anyhow::anyhow!("Invalid configured format"))?;
                println!(
                    "Profile: {}\nServer: {}\nFormat: {}",
                    self.name,
                    server.as_ref().map_or("(not set)", Base::as_str),
                    format
                );
            }
            ConfigCommands::Set(args) => {
                match args.key.as_str() {
                    "server" => {
                        Base::parse(&args.value)?;
                    }
                    "format" => {
                        OutputFormat::from_str(&args.value, false)
                            .map_err(|_| anyhow::anyhow!("Expected json, yaml or table"))?;
                    }
                    _ => bail!("Valid config keys are server and format"),
                }
                if !doc.contains_key(&self.name) {
                    doc[&self.name] = toml_edit::table();
                }
                let field = &mut doc[&self.name][&args.key];
                let mut new_value = toml_edit::Value::from(args.value);
                if let Some(previous) = field.as_value() {
                    *new_value.decor_mut() = previous.decor().clone();
                }
                *field = toml_edit::Item::Value(new_value);
                self.save(&self.dir.join("config.toml"), doc.to_string().as_bytes())?;
                eprintln!("Set {} for profile {}", args.key, self.name);
            }
        }
        Ok(())
    }
}

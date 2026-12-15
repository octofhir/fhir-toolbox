// SPDX-License-Identifier: Apache-2.0
//! Package commands share the Canonical Manager configuration and SQLite store.

use anyhow::{Context, Result, bail, ensure};
use octofhir_canonical_manager::{
    CanonicalManager, FcmConfig, FcmError, InstallOptions, PackageSpec, error::ResolutionError,
    store::Lockfile,
};
use serde_json::{Value, json};

#[derive(clap::Subcommand)]
pub enum Package {
    /// Install a named package and its dependencies. Offline mode requires it in the store.
    Install {
        #[arg(value_name = "NAME@VERSION")]
        spec: String,
        /// Restore missing archives pinned in fcm.lock, or verify only with --offline. Never rewrite the lock.
        #[arg(long)]
        frozen_lockfile: bool,
    },
    /// List installed packages, including all installed versions.
    List,
    /// Resolve a canonical URL in the local store. Append |version to pin a business version.
    Resolve {
        canonical: String,
        /// Restrict resolution to a FHIR release, for example 4.0.1.
        #[arg(long, value_name = "VERSION")]
        fhir_version: Option<String>,
    },
    /// Search the configured registry by name, or installed packages when offline.
    Search { query: String },
    /// Snapshot the configured store as fcm.lock in the working directory.
    Lock {
        /// Check for lockfile drift without writing the file.
        #[arg(long)]
        check: bool,
    },
}

async fn manager() -> Result<CanonicalManager> {
    let config = FcmConfig::load()
        .await
        .context("Cannot load FCM configuration")?;
    CanonicalManager::new(config)
        .await
        .context("Cannot open the FCM package store")
}

// Both parts become path components when Canonical Manager materialises the package.
fn split_spec(spec: &str) -> Result<(&str, &str)> {
    let valid = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_alphanumeric())
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
    };
    spec.split_once('@')
        .filter(|(name, version)| valid(name) && valid(version))
        .with_context(|| format!("Expected name@version, got {spec:?}"))
}

/// FCM supplies exact edges from the stored manifests and registry metadata.
/// Walk the selected guide first, ignoring terminology and built-in core bases.
#[cfg(any(feature = "local", feature = "diff", feature = "mcp"))]
pub async fn installed_package(spec: &str) -> Result<fhir_diff::Loaded> {
    use fhir_diff::package::{holds_no_profiles, is_core, read_folder};
    use std::collections::{HashMap, HashSet, VecDeque};

    let (name, version) = split_spec(spec)?;
    let manager = manager().await?;
    manager.assert_package_complete(name, version).await?;
    let mut pins: HashMap<_, _> = manager
        .build_lockfile()
        .await?
        .packages
        .into_iter()
        .map(|pin| (format!("{}@{}", pin.name, pin.version), pin))
        .collect();
    let mut dirs = Vec::new();
    let mut queue = VecDeque::from([spec.to_owned()]);
    let mut seen = HashSet::new();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let pin = pins
            .remove(&id)
            .with_context(|| format!("Missing installed package {id}"))?;
        let dir = manager.package_dir(&pin.name, &pin.version).await?;
        for dep in &pin.dependencies {
            let (name, _) = split_spec(dep)?;
            if !is_core(name) && !holds_no_profiles(name) {
                queue.push_back(dep.clone());
            }
        }
        dirs.push((dir, id, pin.dependencies));
    }

    tokio::task::spawn_blocking(move || {
        let mut loaded = dirs.into_iter().map(|(dir, id, deps)| -> Result<_> {
            let mut package = read_folder(&dir.join("package")).map_err(anyhow::Error::msg)?;
            ensure!(package.id() == id, "Materialized package differs from {id}");
            for (name, version) in &package.dependencies {
                let dep = format!("{name}@{version}");
                ensure!(
                    deps.contains(&dep),
                    "Unexpected dependency {dep} in materialized {id}"
                );
            }
            // Local overrides may store resources alongside package/ while
            // retaining the manifest inside package/.
            if package.definitions.is_empty() {
                package.definitions = read_folder(&dir).map_err(anyhow::Error::msg)?.definitions;
            }
            Ok(package)
        });
        let package = loaded.next().context("No installed package")??;
        // Pool indexes by URL, last definition wins. Direct bases take precedence.
        let dependencies = loaded.rev().collect::<Result<Vec<_>>>()?;
        Ok(fhir_diff::Loaded {
            package,
            dependencies,
        })
    })
    .await?
}

async fn install(
    manager: &CanonicalManager,
    spec: &str,
    offline: bool,
    frozen: bool,
) -> Result<()> {
    let (name, version) = split_spec(spec)?;
    let root = std::env::current_dir()?;
    if !offline {
        let package = PackageSpec {
            name: name.to_owned(),
            version: version.to_owned(),
            priority: 1,
            url: None,
        };
        let options = InstallOptions {
            frozen_lockfile: frozen,
            project_root: Some(root.clone()),
        };
        manager
            .install_packages_batch_with_options(vec![package], options)
            .await
            .with_context(|| format!("Cannot install {spec}"))?;
    }
    manager.assert_package_complete(name, version).await?;
    if offline && frozen {
        manager.assert_lockfile_unchanged(&root).await?;
    }
    Ok(())
}

pub async fn run(cmd: Package, format: Option<String>, offline: bool) -> Result<u8> {
    let json_output = match format.as_deref() {
        None | Some("text" | "human") => false,
        Some("json") => true,
        Some(other) => bail!("Unsupported package format {other:?}. Choose text or json."),
    };
    let manager = manager().await?;
    match cmd {
        Package::Install {
            spec,
            frozen_lockfile,
        } => {
            install(&manager, &spec, offline, frozen_lockfile).await?;
            if json_output {
                println!("{}", json!({"package": spec, "installed": true}));
            } else {
                println!("Installed: {spec}");
            }
        }
        Package::List => list(&manager, None, json_output).await?,
        Package::Search { query } => {
            let query = query.trim();
            ensure!(!query.is_empty(), "Enter a package name to search for");
            if offline {
                list(&manager, Some(query), json_output).await?;
            } else {
                let mut hits = manager.search_registry(query).await?;
                hits.sort_by(|a, b| a.name.cmp(&b.name));
                if json_output {
                    println!("{}", json!({"source":"registry", "packages":hits}));
                } else {
                    for hit in hits {
                        println!(
                            "{}@{}  {}",
                            hit.name,
                            hit.latest_version,
                            hit.description.unwrap_or_default()
                        );
                    }
                }
            }
        }
        Package::Resolve {
            canonical,
            fhir_version,
        } => {
            let result = match fhir_version {
                Some(release) => {
                    manager
                        .resolve_with_fhir_version(&canonical, &release)
                        .await
                }
                None => manager.resolve(&canonical).await,
            };
            let found = match result {
                Ok(found) => found,
                Err(FcmError::Resolution(ResolutionError::CanonicalUrlNotFound { .. })) => {
                    if json_output {
                        println!("{}", json!({"canonical":canonical,"resource":Value::Null}));
                    } else {
                        eprintln!("No installed resource matches {canonical}");
                    }
                    return Ok(1);
                }
                Err(error) => return Err(error.into()),
            };
            let package = format!("{}@{}", found.package_info.name, found.package_info.version);
            if json_output {
                println!(
                    "{}",
                    json!({
                        "canonical": canonical,
                        "package": package,
                        "fhirVersion": found.package_info.fhir_version,
                        "resource": found.resource.content
                    })
                );
            } else {
                let resource = found.resource;
                println!("{}/{}  {package}", resource.resource_type, resource.id);
                let url = resource.url.as_deref().unwrap_or(&canonical);
                match resource.version {
                    Some(version) => println!("{url}|{version}"),
                    None => println!("{url}"),
                }
            }
        }
        Package::Lock { check } => {
            let root = std::env::current_dir()?;
            if check {
                manager.assert_lockfile_unchanged(&root).await?;
            } else {
                manager.write_lockfile(&root).await?;
            }
            if json_output {
                println!(
                    "{}",
                    json!({"lockfile":Lockfile::FILE_NAME,"checked":check})
                );
            } else {
                println!("{} fcm.lock", if check { "Checked" } else { "Wrote" });
            }
        }
    }
    Ok(0)
}

async fn list(manager: &CanonicalManager, query: Option<&str>, json_output: bool) -> Result<()> {
    let mut packages = manager.list_packages().await?;
    if let Some(query) = query {
        let needle = query.to_ascii_lowercase();
        packages.retain(|id| id.to_ascii_lowercase().contains(&needle));
    }
    packages.sort_unstable();
    if json_output {
        println!("{}", json!({"source":"installed","packages":packages}));
    } else {
        for id in packages {
            println!("{id}");
        }
    }
    Ok(())
}

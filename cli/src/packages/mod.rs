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
        /// Check the result against fcm.lock without updating the lockfile.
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

async fn require_installed(manager: &CanonicalManager, name: &str, version: &str) -> Result<()> {
    let store = manager
        .sqlite_storage_handle()
        .context("Missing SQLite package store")?;
    ensure!(
        store.has_package(name, version).await?,
        "{name}@{version} is not installed. Run `octofhir package install {name}@{version}` online first."
    );
    Ok(())
}

/// Return the installed root first, then its non-core profile dependencies.
/// Use package manifests, not canonical matches or the latest installed version:
/// different packages can declare the same canonical and business version.
#[cfg(any(feature = "local", feature = "diff", feature = "mcp"))]
pub async fn installed_dirs(spec: &str) -> Result<Vec<std::path::PathBuf>> {
    use fhir_diff::package::{holds_no_profiles, is_core};
    use octofhir_canonical_manager::package::PackageManifest;
    use std::collections::{HashSet, VecDeque};

    let manager = manager().await?;
    let mut dirs = Vec::new();
    let mut queue = VecDeque::from([spec.to_owned()]);
    let mut seen = HashSet::new();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let (name, version) = split_spec(&id)?;
        require_installed(&manager, name, version).await?;
        let dir = manager
            .package_dir(name, version)
            .await
            .with_context(|| format!("Cannot open {id}"))?;
        let file = dir.join("package").join("package.json");
        let bytes =
            std::fs::read(&file).with_context(|| format!("Cannot read {}", file.display()))?;
        let manifest: PackageManifest =
            serde_json::from_slice(&bytes).with_context(|| format!("Invalid manifest for {id}"))?;
        ensure!(
            manifest.name == name && manifest.version == version,
            "Expected {id}, found {}@{} in {}",
            manifest.name,
            manifest.version,
            file.display()
        );
        let mut deps: Vec<_> = manifest.dependencies.into_iter().collect();
        deps.sort_unstable();
        for (dep, pin) in deps {
            if is_core(&dep) || holds_no_profiles(&dep) {
                continue;
            }
            queue.push_back(format!("{dep}@{pin}"));
        }
        dirs.push(dir);
    }
    Ok(dirs)
}

/// Load the exact installed profiles. Pool indexes by URL, last definition wins,
/// so put direct dependencies after more distant ones.
/// Registry tarballs store resources in package/. FCM 0.2.17 stores local overrides'
/// resources alongside package/, with their manifest still inside package/.
#[cfg(any(feature = "local", feature = "diff", feature = "mcp"))]
pub async fn installed_package(spec: &str) -> Result<fhir_diff::Loaded> {
    let dirs = installed_dirs(spec).await?;
    tokio::task::spawn_blocking(move || {
        let mut loaded = dirs.into_iter().map(|dir| -> Result<_> {
            let mut package = fhir_diff::package::read_folder(&dir.join("package"))
                .map_err(anyhow::Error::msg)?;
            if package.definitions.is_empty() {
                package.definitions = fhir_diff::package::read_folder(&dir)
                    .map_err(anyhow::Error::msg)?
                    .definitions;
            }
            Ok(package)
        });
        let package = loaded.next().context("No installed package")??;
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
    if frozen {
        let lock = Lockfile::load_or_empty(&root).await?;
        ensure!(
            lock.packages
                .iter()
                .any(|p| p.name == name && p.version == version),
            "{spec} is missing from fcm.lock"
        );
    }
    if offline {
        require_installed(manager, name, version).await?;
        if frozen {
            manager.assert_lockfile_unchanged(&root).await?;
        }
        return Ok(());
    }
    let package = PackageSpec {
        name: name.to_owned(),
        version: version.to_owned(),
        priority: 1,
        url: None,
    };
    let options = InstallOptions {
        frozen_lockfile: frozen,
        project_root: Some(root),
    };
    manager
        .install_packages_batch_with_options(vec![package], options)
        .await
        .with_context(|| format!("Cannot install {spec}"))?;
    require_installed(manager, name, version).await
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
                ensure!(root.join(Lockfile::FILE_NAME).is_file(), "Missing fcm.lock");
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

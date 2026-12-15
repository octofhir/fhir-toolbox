// SPDX-License-Identifier: Apache-2.0
use anyhow::Result;
use fhir_diff::semantic::{self, Catalog};
use std::path::Path;

async fn catalog(spec: &str) -> Result<Catalog> {
    if Path::new(spec).is_dir() {
        return semantic::read_folder(Path::new(spec)).map_err(anyhow::Error::msg);
    }
    #[cfg(feature = "packages")]
    if spec.contains('@') {
        return crate::packages::installed_catalog(spec).await;
    }
    anyhow::bail!("Expected a package folder or an installed package: {spec}")
}

// A contract comparison only needs the root manifest and four resource types.
// Avoid loading profile trees or transitive dependencies solely to label a report.
fn label(spec: &str, fallback: &str) -> Result<String> {
    let path = Path::new(spec);
    if !path.is_dir() {
        return Ok(spec.to_owned());
    }
    let inner = path.join("package");
    let manifest = if inner.is_dir() {
        inner.as_path()
    } else {
        path
    }
    .join("package.json");
    if !manifest.try_exists()? {
        return Ok(fallback.to_owned());
    }
    let document: serde_json::Value = serde_json::from_reader(std::fs::File::open(manifest)?)?;
    Ok(
        match (document["name"].as_str(), document["version"].as_str()) {
            (Some(name), Some(version)) => format!("{name}@{version}"),
            _ => fallback.to_owned(),
        },
    )
}

pub async fn compare(old: &str, new: &str) -> Result<semantic::Report> {
    Ok(semantic::diff(
        &label(old, "old")?,
        &catalog(old).await?,
        &label(new, "new")?,
        &catalog(new).await?,
    ))
}

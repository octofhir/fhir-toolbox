// SPDX-License-Identifier: Apache-2.0
// Copyright 2025-2026 Alexander Streltsov
// Adapted for Toolbox from octofhir/server-rs 6d3789b, crates/octofhir-cli.

use super::OutputFormat;

use serde_json::Value;
use tabled::builder::Builder;
use tabled::settings::Style;

pub fn print_value(value: &Value, format: OutputFormat) -> anyhow::Result<()> {
    match format {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(value)?);
        }
        OutputFormat::Yaml => {
            print!("{}", serde_yaml_ng::to_string(value)?);
        }
        OutputFormat::Table => {
            print_as_table(value)?;
        }
    }
    Ok(())
}

fn print_as_table(value: &Value) -> anyhow::Result<()> {
    if let Some(entries) = extract_bundle_entries(value) {
        if entries.is_empty() {
            println!("No resources found.");
            return Ok(());
        }
        let mut builder = Builder::default();
        builder.push_record(["ID", "ResourceType", "LastUpdated"]);
        for entry in entries {
            let resource = entry.get("resource").unwrap_or(entry);
            let id = resource.get("id").and_then(|v| v.as_str()).unwrap_or("-");
            let rt = resource
                .get("resourceType")
                .and_then(|v| v.as_str())
                .unwrap_or("-");
            let updated = resource
                .get("meta")
                .and_then(|m| m.get("lastUpdated"))
                .and_then(|v| v.as_str())
                .unwrap_or("-");
            builder.push_record([id, rt, updated]);
        }
        let total = value.get("total").and_then(|v| v.as_u64());
        let table = builder.build().with(Style::rounded()).to_string();
        println!("{table}");
        if let Some(total) = total {
            println!("Total: {total}");
        }
    } else {
        // Single resource — show key-value
        let rt = value
            .get("resourceType")
            .and_then(|v| v.as_str())
            .unwrap_or("Resource");
        let id = value.get("id").and_then(|v| v.as_str()).unwrap_or("-");
        println!("Resource: {rt}/{id}");
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

fn extract_bundle_entries(value: &Value) -> Option<&Vec<Value>> {
    if value.get("resourceType")?.as_str()? == "Bundle" {
        value.get("entry")?.as_array()
    } else {
        None
    }
}

pub fn metadata(cs: &Value) {
    let fhir_version = cs
        .get("fhirVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let software_name = cs
        .get("software")
        .and_then(|s| s.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let software_version = cs
        .get("software")
        .and_then(|s| s.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let status = cs
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");

    println!("Server: {} {}", software_name, software_version);
    println!("FHIR Version: {fhir_version}");
    println!("Status: {status}");

    if let Some(rest) = cs.get("rest").and_then(|v| v.as_array()) {
        for r in rest {
            if let Some(resources) = r.get("resource").and_then(|v| v.as_array()) {
                println!("Resources: {} resource types", resources.len());
                let types: Vec<&str> = resources
                    .iter()
                    .filter_map(|r| r.get("type").and_then(|v| v.as_str()))
                    .collect();
                if !types.is_empty() {
                    println!("  {}", types.join(", "));
                }
            }
        }
    }
}

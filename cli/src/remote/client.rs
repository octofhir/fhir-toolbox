// SPDX-License-Identifier: Apache-2.0
// Copyright 2025-2026 Alexander Streltsov
// Adapted for Toolbox from octofhir/server-rs 6d3789b, crates/octofhir-cli.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Method, RequestBuilder};
use serde_json::Value;
use url::{Host, Url};

use super::auth::StoredCredentials;

#[derive(PartialEq, Eq)]
pub struct Base(Url);

impl Base {
    pub fn parse(raw: &str) -> Result<Self> {
        // Reject ambiguous paths before the URL parser can normalize dot segments.
        let rest = raw
            .split_once("://")
            .context("Expected an HTTP(S) deployment URL")?
            .1;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        ensure!(
            !authority.is_empty()
                && !authority.contains('@')
                && !raw.contains(['\\', '?', '#'])
                && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
                && !path.starts_with('/')
                && !path.contains('%')
                && !path.trim_end_matches('/').contains("//")
                && !path.split('/').any(|segment| matches!(segment, "." | "..")),
            "Invalid deployment URL. Remove credentials, query, fragment or ambiguous path"
        );
        let url = Url::parse(raw).context("Invalid deployment URL")?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && !url.path().contains('%'),
            "Expected an HTTP(S) deployment URL"
        );
        let normalized = Url::parse(url.as_str().trim_end_matches('/'))?;
        Ok(Self(normalized))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    fn is_loopback(&self) -> bool {
        match self.0.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain("localhost")) => true,
            _ => false,
        }
    }

    pub fn require_secure(&self) -> Result<()> {
        ensure!(
            self.0.scheme() == "https" || self.is_loopback(),
            "Use HTTPS for authentication outside localhost"
        );
        Ok(())
    }
}

pub fn http(base: &Base) -> Result<Client> {
    let mut builder = Client::builder();
    if base.is_loopback() {
        builder = builder.no_proxy();
    }
    builder
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .context("Cannot initialize HTTP client")
}

pub async fn send(request: RequestBuilder) -> Result<reqwest::Response> {
    request
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .context("HTTP request failed")
}

pub async fn status(base: &Base) -> Result<()> {
    let response = send(http(base)?.get(format!("{}/healthz", base.as_str()))).await?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Health check failed (HTTP {})",
        response.status()
    );
    println!("{} is healthy", base.as_str());
    Ok(())
}

pub struct FhirClient {
    http: Client,
    base: Base,
    auth: Option<StoredCredentials>,
}

impl FhirClient {
    pub fn new(base: Base, auth: Option<StoredCredentials>) -> Result<Self> {
        if let Some(creds) = &auth {
            ensure!(
                creds.base()? == base,
                "Stored credentials belong to another server. Choose another profile or log in again"
            );
            base.require_secure()?;
        }
        Ok(Self {
            http: http(&base)?,
            base,
            auth,
        })
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        params: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let url = format!("{}/fhir/{path}", self.base.as_str());
        let deleting = method == Method::DELETE;
        let mut req = self
            .http
            .request(method, url)
            .header("Accept", "application/fhir+json");
        if let Some(auth) = &self.auth {
            req = match auth {
                StoredCredentials::Basic {
                    username, password, ..
                } => req.basic_auth(username, Some(password)),
                StoredCredentials::Bearer { access_token, .. } => req.bearer_auth(access_token),
            };
        }
        if !params.is_empty() {
            req = req.query(params);
        }
        if let Some(body) = body {
            req = req
                .header("Content-Type", "application/fhir+json")
                .json(body);
        }
        let response = send(req).await?;
        let status = response.status();
        if deleting && status.is_success() {
            return Ok(Value::Null);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(reqwest::Error::without_url)?;
        if !status.is_success() {
            if let Ok(outcome) = serde_json::from_slice::<Value>(&bytes)
                && outcome["resourceType"] == "OperationOutcome"
                && let Some(issues) = outcome["issue"].as_array()
            {
                // Diagnostics and arbitrary response bodies can contain patient data.
                bail!("HTTP {status}: OperationOutcome ({} issues)", issues.len());
            }
            bail!("HTTP {status}");
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).context("Failed to parse FHIR response JSON")
    }
}

#[cfg(test)]
mod tests {
    use super::Base;

    #[test]
    fn deployment_identity_retains_scheme_port_and_tenant() {
        let a = Base::parse("https://example.org/Tenant").unwrap();
        assert!(a == Base::parse("https://EXAMPLE.ORG:443/Tenant/").unwrap());
        for url in [
            "http://example.org/Tenant",
            "https://example.org:8443/Tenant",
            "https://example.org/tenant",
            "https://example.org/Other",
        ] {
            assert!(a != Base::parse(url).unwrap());
        }
        for url in [
            "https://user@example.org",
            "https://example.org?key=1",
            "https://example.org/#id",
            "https://example.org/a/../b",
            "https://example.org/a/%2F/b",
            "file:///tmp/profile",
        ] {
            assert!(Base::parse(url).is_err());
        }
        assert!(
            Base::parse("http://example.org")
                .unwrap()
                .require_secure()
                .is_err()
        );
        assert!(
            Base::parse("http://[::1]:8888")
                .unwrap()
                .require_secure()
                .is_ok()
        );
    }
}

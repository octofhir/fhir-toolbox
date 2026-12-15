// SPDX-License-Identifier: Apache-2.0
// Copyright 2025-2026 Alexander Streltsov
// Adapted for Toolbox from octofhir/server-rs 6d3789b, crates/octofhir-cli.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::client::{Base, http, send};
use super::{AuthFlow, LoginArgs, Profile};

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StoredCredentials {
    Basic {
        server: String,
        username: String,
        password: String,
    },
    Bearer {
        server: String,
        access_token: String,
    },
}

impl StoredCredentials {
    pub fn base(&self) -> Result<Base> {
        Base::parse(match self {
            Self::Basic { server, .. } | Self::Bearer { server, .. } => server,
        })
    }
}

pub fn whoami(profile: &Profile) -> Result<()> {
    let creds = profile.credentials()?.context("Not logged in")?;
    let identity = match &creds {
        StoredCredentials::Basic { username, .. } => {
            format!("Basic (user: {})", username.escape_default())
        }
        StoredCredentials::Bearer { .. } => "Bearer".to_owned(),
    };
    println!(
        "Profile: {}\nServer: {}\nAuth: {}",
        profile.name,
        creds.base()?.as_str(),
        identity
    );
    Ok(())
}

fn stdin_secret() -> Result<String> {
    let mut secret = String::new();
    std::io::stdin().read_line(&mut secret)?;
    Ok(secret.trim_end_matches(['\r', '\n']).to_owned())
}

fn user_password(args: &LoginArgs) -> Result<(&str, &str)> {
    let user = args
        .username
        .as_deref()
        .filter(|s| !s.is_empty())
        .context("--username is required")?;
    let pass = args
        .password
        .as_deref()
        .filter(|s| !s.is_empty())
        .context("Supply a password with --password-stdin")?;
    Ok((user, pass))
}

pub async fn login(profile: &Profile, base: Base, mut args: LoginArgs) -> Result<()> {
    base.require_secure()?;
    ensure!(
        profile.configured_base()?.is_none_or(|b| b == base),
        "The profile is configured for another server. Use config set server or choose another profile"
    );
    if args.password.is_some() || args.client_secret.is_some() {
        eprintln!(
            "Warning: command-line secrets may be visible. Prefer --password-stdin or --client-secret-stdin."
        );
    }
    if args.password_stdin {
        args.password = Some(stdin_secret()?);
    }
    if args.client_secret_stdin {
        args.client_secret = Some(stdin_secret()?);
    }
    let server = base.as_str().to_owned();
    let credentials = match args.auth_flow {
        AuthFlow::Basic => {
            ensure!(
                args.client_id.is_none() && args.client_secret.is_none() && args.scope.is_none(),
                "OAuth options require --auth-flow oauth"
            );
            let (username, password) = user_password(&args)?;
            ensure!(
                !username.contains(':'),
                "Basic usernames cannot contain a colon"
            );
            StoredCredentials::Basic {
                server,
                username: username.into(),
                password: password.into(),
            }
        }
        AuthFlow::OAuth => {
            let id = args
                .client_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .context("--client-id is required for OAuth")?;
            let mut form = vec![("client_id", id)];
            if let Some(scope) = args.scope.as_deref() {
                ensure!(!scope.trim().is_empty(), "OAuth scope cannot be empty");
                form.push(("scope", scope));
            }
            if let Some(secret) = args.client_secret.as_deref() {
                ensure!(
                    !secret.is_empty() && args.username.is_none() && args.password.is_none(),
                    "Use either client credentials or a username and password"
                );
                form.extend([
                    ("grant_type", "client_credentials"),
                    ("client_secret", secret),
                ]);
            } else {
                let (user, pass) = user_password(&args)?;
                form.extend([
                    ("grant_type", "password"),
                    ("username", user),
                    ("password", pass),
                ]);
            }
            let response = send(
                http(&base)?
                    .post(format!("{server}/auth/token"))
                    .form(&form),
            )
            .await?;
            ensure!(
                response.status().is_success(),
                "OAuth login failed (HTTP {})",
                response.status()
            );
            #[derive(Deserialize)]
            struct Token {
                access_token: String,
            }
            let token = response
                .json::<Token>()
                .await
                .map_err(|_| anyhow::anyhow!("Invalid OAuth token response"))?;
            ensure!(
                !token.access_token.is_empty()
                    && token.access_token.bytes().all(|b| b.is_ascii_graphic()),
                "Invalid OAuth token"
            );
            StoredCredentials::Bearer {
                server,
                access_token: token.access_token,
            }
        }
    };
    profile.login(&credentials)?;
    eprintln!(
        "Saved credentials for {} (profile {})",
        base.as_str(),
        profile.name
    );
    Ok(())
}

use anyhow::{Result, ensure};
use octofhir_ucum::{
    analyse,
    fhir::{FhirQuantity, convert_quantity},
};
use serde_json::json;

#[derive(clap::Subcommand)]
pub enum Ucum {
    /// Check a case-sensitive unit code.
    Validate { code: String },
    /// Convert a numeric quantity, for example 1000 mg g.
    Convert {
        #[arg(allow_negative_numbers = true)]
        value: f64,
        from: String,
        to: String,
    },
}

pub fn run(cmd: Ucum, format: Option<&str>) -> Result<u8> {
    let json = match format.unwrap_or("human") {
        "human" => false,
        "json" => true,
        other => anyhow::bail!("Unsupported UCUM format: {other}"),
    };
    let (valid, result, text) = match cmd {
        Ucum::Validate { code } => {
            ensure!(!code.trim().is_empty(), "Expected a UCUM code");
            match analyse(&code) {
                Ok(unit) => (
                    true,
                    json!({"valid":true,"code":code,"dimension":unit.dimension.to_string()}),
                    format!("{code} is valid ({})", unit.dimension),
                ),
                Err(err) => (
                    false,
                    json!({"valid":false,"code":code,"error":err.to_string()}),
                    format!("{code} is invalid: {err}"),
                ),
            }
        }
        Ucum::Convert { value, from, to } => {
            ensure!(value.is_finite(), "Expected a finite number");
            let quantity = FhirQuantity::with_ucum_code(value, &from);
            let converted = convert_quantity(&quantity, &to).map_err(|e| anyhow::anyhow!("{e}"))?;
            ensure!(
                converted.value.is_finite(),
                "Conversion produced a non-finite value"
            );
            (
                true,
                serde_json::to_value(&converted)?,
                format!("{} {to}", converted.value),
            )
        }
    };
    println!("{}", if json { result.to_string() } else { text });
    Ok(u8::from(!valid))
}

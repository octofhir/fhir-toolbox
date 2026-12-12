//! UCUM tools share the quantity implementation with embedded applications.

use octofhir_ucum::{
    analyse,
    fhir::{FhirQuantity, convert_quantity},
    is_comparable,
};
use serde_json::{Value, json};

use crate::Error;

pub(crate) fn tools() -> [Value; 2] {
    let code = json!({"type":"string","minLength":1,"description":"Case-sensitive UCUM code"});
    [
        json!({"name": "inspect_unit", "title": "Inspect a UCUM unit",
            "description": "Check a UCUM expression, show its dimension and optionally test compatibility with another code. A valid unit may have a limited conversion domain.",
            "annotations":{"readOnlyHint":true},
            "inputSchema":{"type":"object","required":["code"],"properties":{
                "code":code, "compareTo":code
            }}
        }),
        json!({"name": "convert_quantity", "title": "Convert a measured quantity",
            "description": "Convert a numeric FHIR Quantity to a UCUM code. Return the converted measurement fields, including any adjusted comparator. Uses code, never the display label.",
            "annotations":{"readOnlyHint":true},
            "inputSchema":{"type":"object","required":["quantity","to"],"properties":{
                "quantity":{"type":"object","required":["value","system","code"],"properties":{
                    "value":{"type":"number"},
                    "comparator":{"type":"string","enum":["<","<=",">=",">","ad"]},
                    "system":{"type":"string","const":"http://unitsofmeasure.org"},
                    "unit":{"type":"string"}, "code":code
                }},
                "to":code
            }}
        }),
    ]
}

fn code<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, Error> {
    arguments[name]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::InvalidArguments(format!("{name} must be a nonempty UCUM code")))
}

pub(crate) fn inspect(arguments: &Value) -> Result<Value, Error> {
    let unit = code(arguments, "code")?;
    let other = arguments
        .get("compareTo")
        .map(|_| code(arguments, "compareTo"))
        .transpose()?;
    let analysis = match analyse(unit) {
        Ok(analysis) => analysis,
        Err(error) => return Ok(json!({"code":unit,"valid":false,"error":error.to_string()})),
    };
    let mut result = json!({
        "code":unit, "valid":true,
        "dimension":analysis.dimension.to_string(),
        "dimensionless":analysis.is_dimensionless,
        "arbitrary":analysis.arbitrary,
        "special":analysis.special.is_some(),
    });
    if let Some(other) = other {
        result["compareTo"] = json!(other);
        result["compatible"] = json!(
            is_comparable(unit, other)
                .map_err(|error| Error::InvalidArguments(format!("compareTo: {error}")))?
        );
    }
    Ok(result)
}

pub(crate) fn convert(arguments: &Value) -> Result<Value, Error> {
    let target = code(arguments, "to")?;
    let input = &arguments["quantity"];
    code(input, "code")?;
    let quantity: FhirQuantity = serde_json::from_value(input.clone())
        .map_err(|error| Error::InvalidArguments(format!("invalid quantity: {error}")))?;
    if input.get("comparator").is_some()
        && !matches!(
            quantity.comparator.as_deref(),
            Some("<" | "<=" | ">=" | ">" | "ad")
        )
    {
        return Err(Error::InvalidArguments(
            "invalid quantity comparator".into(),
        ));
    }
    let value =
        convert_quantity(&quantity, target).map_err(|error| Error::Failed(error.to_string()))?;
    let mut result =
        json!({"value":value.value,"code":value.code,"system":value.system,"unit":value.unit});
    if let Some(comparator) = value.comparator {
        result["comparator"] = json!(comparator);
    }
    Ok(json!({"quantity":result}))
}

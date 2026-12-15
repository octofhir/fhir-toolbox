//! The tools on a small package, and over the protocol.

use std::path::PathBuf;

use fhir_toolbox::Toolbox;
#[cfg(feature = "mcp")]
use fhir_toolbox::mcp::Server;
use octofhir_fhirschema::FhirVersion;
#[cfg(feature = "mcp")]
use rmcp::ServiceExt;
use serde_json::{Value, json};
#[cfg(feature = "mcp")]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn package() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("package");
    std::fs::create_dir(&folder).unwrap();
    let write = |name: &str, value: Value| {
        std::fs::write(folder.join(name), value.to_string()).unwrap();
    };
    write(
        "package.json",
        json!({"name": "example.ig", "version": "1.0.0", "fhirVersions": ["4.0.1"]}),
    );
    write(
        "StructureDefinition-named-patient.json",
        json!({
            "resourceType": "StructureDefinition",
            "url": "http://example.org/StructureDefinition/named-patient",
            "name": "NamedPatient", "title": "Patient with a name", "status": "active",
            "fhirVersion": "4.0.1", "kind": "resource", "abstract": false, "type": "Patient",
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
            "derivation": "constraint",
            "differential": {"element": [
                {"id": "Patient", "path": "Patient"},
                {"id": "Patient.name", "path": "Patient.name", "min": 1, "mustSupport": true},
            ]},
        }),
    );
    write(
        "StructureDefinition-nickname.json",
        json!({
            "resourceType": "StructureDefinition",
            "url": "http://example.org/StructureDefinition/nickname",
            "name": "Nickname", "status": "active", "fhirVersion": "4.0.1",
            "kind": "complex-type", "abstract": false, "type": "Extension",
            "context": [{"type": "element", "expression": "Patient"}],
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Extension",
            "derivation": "constraint",
            "differential": {"element": [
                {"id": "Extension", "path": "Extension"},
                {"id": "Extension.value[x]", "path": "Extension.value[x]",
                 "type": [{"code": "string"}]},
            ]},
        }),
    );
    (directory, folder)
}

async fn toolbox(folder: &std::path::Path) -> Toolbox {
    Toolbox::builder(FhirVersion::R4)
        .package(folder.to_str().unwrap())
        .build()
        .await
        .unwrap()
}

#[tokio::test]
async fn profiles_and_extensions_are_found_and_described() {
    let (_directory, folder) = package();
    let toolbox = toolbox(&folder).await;
    assert_eq!(toolbox.packages(), ["example.ig@1.0.0"]);

    let found = toolbox
        .call(
            "find_profiles",
            &json!({"query": "with name", "type": "Patient"}),
        )
        .await
        .unwrap();
    assert_eq!(found["total"], 1);
    assert_eq!(found["profiles"][0]["name"], "NamedPatient");
    assert_eq!(found["profiles"][0]["package"], "example.ig@1.0.0");
    let none = toolbox
        .call("find_profiles", &json!({"type": "Observation"}))
        .await
        .unwrap();
    assert_eq!(none["total"], 0);

    let extensions = toolbox
        .call("find_extensions", &json!({"context": "Patient"}))
        .await
        .unwrap();
    assert_eq!(extensions["extensions"][0]["name"], "Nickname");
    assert_eq!(extensions["extensions"][0]["context"], json!(["Patient"]));

    let described = toolbox
        .call("describe_profile", &json!({"profile": "NamedPatient"}))
        .await
        .unwrap();
    assert_eq!(described["elements"][1]["path"], "Patient.name");
    assert_eq!(described["elements"][1]["min"], 1);
    assert!(
        toolbox
            .call("describe_profile", &json!({"profile": "Unknown"}))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_resource_is_validated_against_fhir_and_a_profile() {
    let (_directory, folder) = package();
    let toolbox = toolbox(&folder).await;
    let profile = "http://example.org/StructureDefinition/named-patient";

    let plain = json!({"resourceType": "Patient", "gender": "female"});
    let core = toolbox
        .call("validate_resource", &json!({"resource": plain}))
        .await
        .unwrap();
    assert_eq!(core["valid"], true, "{core}");

    let without_name = toolbox
        .call(
            "validate_resource",
            &json!({"resource": plain, "profile": profile}),
        )
        .await
        .unwrap();
    assert_eq!(without_name["valid"], false, "{without_name}");

    let named = json!({"resourceType": "Patient", "name": [{"family": "Doe"}]});
    let with_name = toolbox
        .call(
            "validate_resource",
            &json!({"resource": named, "profile": profile}),
        )
        .await
        .unwrap();
    assert_eq!(with_name["valid"], true, "{with_name}");

    let broken = json!({"resourceType": "Patient", "nonsense": true});
    let invalid = toolbox
        .call("validate_resource", &json!({"resource": broken}))
        .await
        .unwrap();
    assert_eq!(invalid["valid"], false, "{invalid}");
}

#[tokio::test]
async fn fhirpath_and_views_run_on_resources() {
    let (_directory, folder) = package();
    let toolbox = toolbox(&folder).await;
    let patient = json!({"resourceType": "Patient", "id": "p",
        "name": [{"family": "Doe", "given": ["Ann"]}]});

    let evaluated = toolbox
        .call(
            "evaluate_fhirpath",
            &json!({"expression": "name.given.first()", "resource": patient}),
        )
        .await
        .unwrap();
    assert_eq!(evaluated["result"], json!(["Ann"]));
    assert!(
        toolbox
            .call("evaluate_fhirpath", &json!({"expression": "1 +"}))
            .await
            .is_err()
    );

    let view = json!({"resourceType": "ViewDefinition", "status": "active", "resource": "Patient",
        "select": [{"column": [
            {"name": "id", "path": "id"},
            {"name": "family", "path": "name.family.first()"}]}]});
    let rows = toolbox
        .call("run_view", &json!({"view": view, "resources": [patient]}))
        .await
        .unwrap();
    assert_eq!(rows["rows"], json!([{"id": "p", "family": "Doe"}]));
}

#[cfg(feature = "mcp")]
#[tokio::test]
async fn the_protocol_lists_and_calls_tools() {
    let (_directory, folder) = package();
    let load = || fhir_diff::load(folder.to_str().unwrap()).unwrap();
    let impact = fhir_toolbox::impact::Impact::new(load(), load())
        .await
        .unwrap();
    let catalog = fhir_diff::semantic::Catalog::new();
    let contracts = fhir_diff::semantic::diff("original", &catalog, "proposed", &catalog);
    let server = Server::new(toolbox(&folder).await)
        .with_impact(impact)
        .with_contracts(contracts);
    let (client, transport) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        let running = server.serve(transport).await.unwrap();
        running.waiting().await.unwrap();
    });
    let (read, mut write) = tokio::io::split(client);
    let mut lines = BufReader::new(read).lines();
    let mut ask = async |message: Value| {
        write
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
        if message.get("id").is_none() {
            return Value::Null;
        }
        let line = lines.next_line().await.unwrap().unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };

    let hello = ask(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}}),
    )
    .await;
    assert_eq!(hello["result"]["serverInfo"]["name"], "fhir-toolbox");
    ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;

    let listed = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools.len(),
        if cfg!(feature = "units") { 13 } else { 11 },
        "{listed}"
    );
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);

    let call = |id: i64, name: &str, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}})
    };
    let contracts = ask(call(18, "compare_contracts", json!({}))).await;
    assert_eq!(contracts["result"]["structuredContent"]["new"], "proposed");
    let bad = ask(call(19, "compare_contracts", json!({"path":"untrusted"}))).await;
    assert!(bad.get("error").is_some());
    let sensitive = ask(call(
        22,
        "assess_impact",
        json!({"resource":{"resourceType":"Patient","PrivateKey.smith":"privateValue"}}),
    ))
    .await;
    assert!(!sensitive.to_string().contains("PrivateKey"));
    assert!(!sensitive.to_string().contains("privateValue"));
    let assessment = ask(call(
        20,
        "assess_impact",
        json!({"resource":{"resourceType":"Patient","active":true}}),
    ))
    .await;
    assert_eq!(
        assessment["result"]["structuredContent"]["status"], "unchanged_invalid",
        "{assessment}"
    );
    let rejected = ask(call(
        21,
        "assess_impact",
        json!({"resource":{"resourceType":"Patient"},"from":"untrusted"}),
    ))
    .await;
    assert!(rejected.get("error").is_some());
    let done = ask(call(3, "evaluate_fhirpath", json!({"expression": "1 + 1"}))).await;
    assert_eq!(done["result"]["structuredContent"]["result"], json!([2]));
    let failed = ask(call(4, "evaluate_fhirpath", json!({"expression": "1 +"}))).await;
    assert_eq!(failed["result"]["isError"], true);
    #[cfg(feature = "units")]
    {
        let measured = ask(call(
            6,
            "inspect_unit",
            json!({"code":"kg","compareTo":"g"}),
        ))
        .await;
        assert_eq!(measured["result"]["structuredContent"]["compatible"], true);
    }
    let unknown = ask(call(5, "nothing", json!({}))).await;
    assert_eq!(unknown["error"]["code"], -32602);
}

#[cfg(not(feature = "registry"))]
#[tokio::test]
async fn registry_specs_fail_explicitly_in_local_builds() {
    let result = Toolbox::builder(FhirVersion::R4)
        .package("example.ig@1.0.0")
        .build()
        .await;
    let Err(error) = result else {
        panic!("registry request unexpectedly succeeded")
    };
    assert!(error.to_string().contains("registry"), "{error}");
}

const PROFILE: &str = "http://example.org/StructureDefinition/named-patient";

fn edit_profile(folder: &std::path::Path, update: impl FnOnce(&mut Value)) {
    let path = folder.join("StructureDefinition-named-patient.json");
    let mut value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    update(&mut value);
    std::fs::write(path, value.to_string()).unwrap();
}

#[tokio::test]
async fn validation_uses_the_same_exact_version_as_description_in_either_load_order() {
    let (_first, first) = package();
    let (_second, second) = package();
    edit_profile(&first, |p| p["version"] = json!("1"));
    std::fs::write(
        second.join("package.json"),
        json!({"name":"other.ig","version":"9.0"}).to_string(),
    )
    .unwrap();
    edit_profile(&second, |p| {
        p["version"] = json!("2");
        p["differential"]["element"][1] = json!({
            "id":"Patient.birthDate", "path":"Patient.birthDate", "min":1, "max":"1",
            "minValueDate":"1900-01-01", "maxValueDate":"2030-01-01",
            "constraint":[{"key":"example","severity":"error","human":"Birth date required","expression":"exists()"}]
        });
    });
    for (a, b) in [(&first, &second), (&second, &first)] {
        let toolbox = Toolbox::builder(FhirVersion::R4)
            .package(a.to_str().unwrap())
            .package(b.to_str().unwrap())
            .build()
            .await
            .unwrap();
        let named = json!({"resourceType":"Patient","name":[{"family":"Doe"}]});
        let dated = json!({"resourceType":"Patient","birthDate":"1990-01-01"});
        for (version, path, accepted, rejected) in [
            ("1", "Patient.name", &named, &dated),
            ("2", "Patient.birthDate", &dated, &named),
        ] {
            let key = format!("{PROFILE}|{version}");
            let description = toolbox
                .call("describe_profile", &json!({"profile":key}))
                .await
                .unwrap();
            assert_eq!(description["elements"][1]["path"], path);
            assert_eq!(description["canonical"], key);
            assert_eq!(description["version"], version);
            if version == "2" {
                assert_eq!(description["elements"][1]["minValueDate"], "1900-01-01");
                assert_eq!(
                    description["elements"][1]["constraint"][0]["key"],
                    "example"
                );
            }
            for (input, valid) in [(accepted, true), (rejected, false)] {
                let result = toolbox
                    .call(
                        "validate_resource",
                        &json!({"profile":key,"resource":input}),
                    )
                    .await
                    .unwrap();
                assert_eq!(result["valid"], valid, "{key}: {result}");
            }
        }
        for profile in [
            "NamedPatient",
            PROFILE,
            "NamedPatient|9.0",
            "NamedPatient|",
            "NamedPatient|1|2",
            "",
        ] {
            let args = json!({"profile":profile,"resource":named});
            for tool in ["describe_profile", "validate_resource"] {
                assert!(
                    toolbox.call(tool, &args).await.is_err(),
                    "{tool} accepted {profile}"
                );
            }
        }
    }
}

#[tokio::test]
async fn short_names_resolve_to_canonical_schemas_and_wrong_inputs_fail_explicitly() {
    let (_dir, folder) = package();
    let toolbox = toolbox(&folder).await;
    let plain = json!({"resourceType":"Patient","active":true});
    let result = toolbox
        .call(
            "validate_resource",
            &json!({"resource":plain,"profile":"NamedPatient"}),
        )
        .await
        .unwrap();
    assert_eq!(result["valid"], false, "{result}");
    for args in [
        json!({"resource":plain,"profile":true}),
        json!({"resource":plain,"profile":null}),
        json!({"resource":plain,"profile":"NamedPatient|1.0.0"}),
        json!({"resource":{"resourceType":"Observation"},"profile":"NamedPatient"}),
    ] {
        assert!(
            toolbox.call("validate_resource", &args).await.is_err(),
            "{args}"
        );
    }
}

#[tokio::test]
async fn invalid_or_missing_bases_cannot_yield_a_successful_validation() {
    let (_dir, folder) = package();
    for (field, value) in [
        ("status", json!(42)),
        ("baseDefinition", Value::Null),
        (
            "baseDefinition",
            json!("http://example.org/StructureDefinition/missing"),
        ),
        ("baseDefinition", json!(PROFILE)),
    ] {
        edit_profile(&folder, |p| {
            p["status"] = json!("active");
            p[field] = value;
        });
        let toolbox = toolbox(&folder).await;
        let args = json!({"resource":{"resourceType":"Patient","name":[{"family":"Doe"}]},"profile":PROFILE});
        toolbox.call("describe_profile", &args).await.unwrap();
        assert!(toolbox.call("validate_resource", &args).await.is_err());
    }
}

#[tokio::test]
async fn compare_follows_each_versions_own_base_and_pages_results() {
    let (_a, a) = package();
    let (_b, b) = package();
    let derived = "http://example.org/StructureDefinition/derived";
    for (folder, version, min) in [(&a, "1", 0), (&b, "2", 1)] {
        std::fs::write(
            folder.join("package.json"),
            json!({"name":"sample","version":version}).to_string(),
        )
        .unwrap();
        edit_profile(folder, |p| {
            p["version"] = json!(version);
            p["differential"]["element"][1]["min"] = json!(min);
        });
        std::fs::write(
            folder.join("derived.json"),
            json!({
                "resourceType":"StructureDefinition","url":derived, "version":version,
                "name":"Derived", "status":"active","type":"Patient","kind":"resource",
                "derivation":"constraint","baseDefinition":format!("{PROFILE}|{version}"),
                "differential":{"element":[{"id":"Patient","path":"Patient"}]}
            })
            .to_string(),
        )
        .unwrap();
    }
    let toolbox = Toolbox::builder(FhirVersion::R4)
        .package(a.to_str().unwrap())
        .package(b.to_str().unwrap())
        .build()
        .await
        .unwrap();
    let inventory = toolbox.call("list_packages", &json!({})).await.unwrap();
    assert_eq!(
        inventory,
        json!({"fhir":"r4","packages":["sample@1","sample@2"],"profiles":4,"extensions":2})
    );
    let found = toolbox
        .call(
            "find_profiles",
            &json!({"query":"Derived","offset":1,"limit":1}),
        )
        .await
        .unwrap();
    assert_eq!(found["total"], 2);
    assert_eq!(found["profiles"][0]["canonical"], format!("{derived}|2"));
    let mut args = json!({"before":"Derived|1","after":format!("{derived}|2")});
    let full = toolbox.call("compare_profiles", &args).await.unwrap();
    assert_eq!(full["status"], "changed", "{full}");
    assert_eq!(full["counts"]["breaking"], 1, "{full}");
    let changes = full["changes"].as_array().unwrap();
    assert!(
        changes
            .iter()
            .any(|change| change["rule"] == "min-increased" && change["path"] == "Patient.name"),
        "{full}"
    );
    args["offset"] = json!(1);
    args["limit"] = json!(1);
    let page = toolbox.call("compare_profiles", &args).await.unwrap();
    assert_eq!(page["counts"], full["counts"]);
    assert_eq!(
        page["changes"],
        json!(changes.iter().skip(1).take(1).collect::<Vec<_>>())
    );
    let same = toolbox
        .call(
            "compare_profiles",
            &json!({"before":"Derived|2","after":"Derived|2"}),
        )
        .await
        .unwrap();
    assert_eq!(same["status"], "unchanged", "{same}");
    assert_eq!(same["total"], 0);
    for tool in ["find_profiles", "find_extensions", "compare_profiles"] {
        args["offset"] = json!(-1);
        assert!(toolbox.call(tool, &args).await.is_err());
    }
    assert!(
        toolbox
            .call(
                "compare_profiles",
                &json!({"before":"Derived|1","after":"NamedPatient|2"})
            )
            .await
            .is_err()
    );
}

#[cfg(feature = "units")]
#[tokio::test]
async fn ucum_codes_are_case_sensitive_and_conversion_preserves_bounds() {
    let toolbox = Toolbox::builder(FhirVersion::R4).build().await.unwrap();
    let speed = toolbox
        .call("inspect_unit", &json!({"code":"km/h","compareTo":"m/s"}))
        .await
        .unwrap();
    assert_eq!(speed["dimension"], "L.T-1");
    assert_eq!(speed["compatible"], true);
    let bad = toolbox
        .call("inspect_unit", &json!({"code":"invalid_unit"}))
        .await
        .unwrap();
    assert_eq!(bad["valid"], false);
    let wrong = toolbox
        .call("inspect_unit", &json!({"code":"mg","compareTo":"mg/L"}))
        .await
        .unwrap();
    assert_eq!(wrong["compatible"], false);
    let system = "http://unitsofmeasure.org";
    let mut args =
        json!({"quantity":{"value":500,"unit":"display","code":"mg","system":system},"to":"g"});
    let converted = toolbox.call("convert_quantity", &args).await.unwrap();
    assert_eq!(
        converted,
        json!({"quantity":{"value":0.5,"code":"g","unit":"g","system":system}})
    );
    args["to"] = json!("s");
    assert!(toolbox.call("convert_quantity", &args).await.is_err());
    args = json!({"quantity":{"value":7.0,"code":"[pH]","comparator":"<=","system":system},"to":"mol/L"});
    let bound = toolbox.call("convert_quantity", &args).await.unwrap();
    assert_eq!(bound["quantity"]["comparator"], ">=");
    assert!((bound["quantity"]["value"].as_f64().unwrap() - 1e-7).abs() < 1e-15);
    for (key, bad) in [
        ("comparator", json!("≈")),
        ("system", json!("wrong")),
        ("code", json!("")),
        ("value", json!("500")),
    ] {
        let mut invalid = args.clone();
        invalid["quantity"][key] = bad;
        assert!(
            toolbox.call("convert_quantity", &invalid).await.is_err(),
            "{key}"
        );
    }
}

#[cfg(not(feature = "units"))]
#[tokio::test]
async fn unit_tools_are_omitted_when_disabled() {
    let toolbox = Toolbox::builder(FhirVersion::R4).build().await.unwrap();
    for name in ["inspect_unit", "convert_quantity"] {
        assert!(!toolbox.tools().iter().any(|t| t["name"] == name));
        assert!(matches!(
            toolbox.call(name, &json!({})).await,
            Err(fhir_toolbox::Error::UnknownTool(_))
        ));
    }
}

#[tokio::test]
async fn batch_preserves_order_and_distinguishes_failed_checks_from_invalid_resources() {
    let (_directory, folder) = package();
    let toolbox = toolbox(&folder).await;
    let resources = json!([
        {"resourceType":"Patient"},
        {"resourceType":"Organization"},
        {},
        {"resourceType":"Patient","name":[{"family":"Doe"}]}
    ]);
    let out = toolbox
        .call(
            "validate_many",
            &json!({"resources":resources,"profile":"NamedPatient"}),
        )
        .await
        .unwrap();
    assert_eq!(out["valid"], 1, "{out}");
    assert_eq!(out["invalid"], 1);
    assert_eq!(out["failed"], 2);
    assert_eq!(out["total"], 4);
    for (index, input) in resources.as_array().unwrap().iter().enumerate() {
        let mut row = out["results"][index].clone();
        assert_eq!(
            row.as_object_mut().unwrap().remove("index"),
            Some(json!(index))
        );
        match toolbox
            .call(
                "validate_resource",
                &json!({"resource":input,"profile":"NamedPatient"}),
            )
            .await
        {
            Ok(single) => assert_eq!(row, single),
            Err(e) => assert_eq!(row["error"], e.to_string()),
        }
    }
    for args in [
        json!({"resources":[]}),
        json!({"resources":vec![json!({});101]}),
        json!({"resources":resources,"profile":"Missing"}),
    ] {
        assert!(toolbox.call("validate_many", &args).await.is_err());
    }
    let out = toolbox
        .call(
            "validate_many",
            &json!({"resources":[{"resourceType":"Patient"},{"resourceType":"Organization","name":"Example"}]}),
        )
        .await
        .unwrap();
    assert_eq!(out["valid"], 2, "{out}");
}

#[tokio::test]
async fn host_packages_supply_bases_without_files_or_registry_access() {
    let profile = |name: &str, base: &str, elements: Value| fhir_diff::Definition {
        file: format!("StructureDefinition-{name}.json"),
        json: json!({
            "resourceType": "StructureDefinition",
            "url": format!("http://example.org/StructureDefinition/{name}"),
            "name": name, "status": "active", "type": "Patient", "kind": "resource",
            "derivation": "constraint", "baseDefinition": base,
            "differential": {"element": elements}
        }),
    };
    let base = fhir_diff::Package {
        name: "example.base".into(),
        version: "1".into(),
        definitions: vec![profile(
            "BasePatient",
            "http://hl7.org/fhir/StructureDefinition/Patient",
            json!([
                {"id":"Patient","path":"Patient"},
                {"id":"Patient.name","path":"Patient.name","min":1}
            ]),
        )],
        ..Default::default()
    };
    let root = fhir_diff::Package {
        name: "example.ig".into(),
        version: "2".into(),
        definitions: vec![profile(
            "DerivedPatient",
            "http://example.org/StructureDefinition/BasePatient",
            json!([
                {"id":"Patient","path":"Patient"}
            ]),
        )],
        ..Default::default()
    };
    let toolbox = Toolbox::builder(FhirVersion::R4)
        .loaded_package(fhir_diff::Loaded {
            package: root,
            dependencies: vec![base.clone(), base],
        })
        .build()
        .await
        .unwrap();
    assert_eq!(toolbox.packages(), ["example.ig@2", "example.base@1"]);
    for (resource, valid) in [
        (json!({"resourceType":"Patient"}), false),
        (
            json!({"resourceType":"Patient","name":[{"family":"Doe"}]}),
            true,
        ),
    ] {
        let result = toolbox
            .call(
                "validate_resource",
                &json!({"profile":"DerivedPatient","resource":resource}),
            )
            .await
            .unwrap();
        assert_eq!(result["valid"], valid, "{result}");
    }
}

#[tokio::test]
async fn mixed_package_sources_keep_the_first_copy_of_each_version() {
    let (_dir, folder) = package();
    let folder = folder.to_str().unwrap();
    let mut supplied = fhir_diff::load(folder).unwrap();
    supplied
        .package
        .definitions
        .retain(|d| d.json["type"] == "Patient");
    supplied.package.definitions[0].json["name"] = json!("HostPatient");
    let mut next = supplied.package.clone();
    next.version = "2.0.0".into();
    next.definitions.clear();
    supplied.dependencies.push(next);
    let builder = || Toolbox::builder(FhirVersion::R4);
    for (input, name) in [
        (
            builder().loaded_package(supplied.clone()).package(folder),
            "HostPatient",
        ),
        (
            builder().package(folder).loaded_package(supplied),
            "NamedPatient",
        ),
    ] {
        let toolbox = input.build().await.unwrap();
        assert_eq!(toolbox.packages(), ["example.ig@1.0.0", "example.ig@2.0.0"]);
        let found = toolbox.call("find_profiles", &json!({})).await.unwrap();
        assert_eq!(found["total"], 1);
        assert_eq!(found["profiles"][0]["name"], name);
    }
}

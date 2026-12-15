//! A toolbox over the Model Context Protocol.

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;

use crate::{Error, Toolbox};

/// A [`Toolbox`] as an MCP server: give it to [`rmcp::ServiceExt::serve`] with a transport.
#[derive(Clone)]
pub struct Server(
    Arc<Toolbox>,
    Option<Arc<crate::impact::Impact>>,
    Option<Arc<fhir_diff::semantic::Report>>,
);

impl Server {
    pub fn new(toolbox: Toolbox) -> Self {
        Self(Arc::new(toolbox), None, None)
    }

    /// Expose a fixed semantic diff without granting the caller file or network access.
    pub fn with_contracts(mut self, report: fhir_diff::semantic::Report) -> Self {
        self.2 = Some(Arc::new(report));
        self
    }

    /// Expose a fixed pair of preloaded guides. Clients cannot choose paths or registries.
    pub fn with_impact(mut self, impact: crate::impact::Impact) -> Self {
        self.1 = Some(Arc::new(impact));
        self
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("fhir-toolbox", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self
            .0
            .tools()
            .into_iter()
            .chain(self.1.as_ref().map(|_|serde_json::json!({
                "name":"assess_impact","title":"Assess guide upgrade impact",
                "description":"Validate one resource against the two preconfigured guides. Returns validation outcomes and issues. No terminology service is contacted.",
                "annotations":{"readOnlyHint":true},
                "inputSchema":{"type":"object","additionalProperties":false,"required":["resource"],"properties":{
                    "resource":{"type":"object"},"profile":{"type":"string","description":"Unversioned canonical profile URL"}
                }}
            })))
            .chain(self.2.as_ref().map(|_|serde_json::json!({
                "name":"compare_contracts","title":"Compare guide contracts",
                "description":"Compare terminology, search parameters and capabilities in the preconfigured root packages. Potential changes only.",
                "annotations":{"readOnlyHint":true},
                "inputSchema":{"type":"object","additionalProperties":false,"properties":{}}
            })))
            .map(serde_json::from_value::<Tool>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        if request.name == "compare_contracts"
            && let Some(report) = &self.2
        {
            if arguments != serde_json::json!({}) {
                return Err(ErrorData::invalid_params("Expected no arguments", None));
            }
            return Ok(CallToolResult::structured(serde_json::json!(report.as_ref())).into());
        }
        if request.name == "assess_impact"
            && let Some(pair) = &self.1
        {
            if !arguments["resource"].is_object()
                || arguments.get("profile").is_some_and(|v| !v.is_string())
                || arguments
                    .as_object()
                    .unwrap()
                    .keys()
                    .any(|k| k != "profile" && k != "resource")
            {
                return Err(ErrorData::invalid_params(
                    "Expected a resource and optional profile URL",
                    None,
                ));
            }
            let mut result = pair
                .assess(&arguments["resource"], arguments["profile"].as_str())
                .await;
            // Free-form validator messages can include resource values.
            for side in ["before", "after"] {
                if let Some(map) = result[side].as_object_mut() {
                    if let Some(error) = map.get_mut("error") {
                        *error = serde_json::json!("Assessment unresolved");
                    }
                    if let Some(issues) = map.get_mut("issues").and_then(Value::as_array_mut) {
                        for issue in issues {
                            if let Some(fields) = issue.as_object_mut() {
                                fields.remove("message");
                            }
                        }
                    }
                }
            }
            return Ok(CallToolResult::structured(result).into());
        }
        match self.0.call(&request.name, &arguments).await {
            Ok(value) => Ok(CallToolResult::structured(value).into()),
            Err(Error::UnknownTool(tool)) => Err(ErrorData::invalid_params(
                format!("no such tool: {tool}"),
                None,
            )),
            Err(error) => {
                Ok(CallToolResult::error(vec![ContentBlock::text(error.to_string())]).into())
            }
        }
    }
}

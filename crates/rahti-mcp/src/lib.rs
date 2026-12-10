#[cfg(feature = "http")]
mod http;
mod project;

#[cfg(feature = "http")]
pub use http::routes as http_routes;

use rmcp::{
    RoleServer, ServerHandler,
    handler::server::{
        router::tool::ToolRouter,
        wrapper::{Json, Parameters},
    },
    model::{
        ErrorData, ListResourcesResult, PaginatedRequestParams, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
        ServerConfig,
    },
    schemars,
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::Value;

pub use project::Project;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct DiagnosticsRequest {
    #[schemars(description = "Number of newest JSONL entries to return (1-200; default 50)")]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ConventionRequest {
    #[schemars(
        description = "A section heading, or words from one: \"Forms\", \"Typed Scripts\", \"State Reads\""
    )]
    topic: Option<String>,
    #[schemars(description = "Words to find anywhere in a section: \"upload size limit\"")]
    query: Option<String>,
    #[schemars(
        description = "Search only this document: \"pulsepoint\", \"rpc-and-uploads\", \"routing\""
    )]
    document: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ExplainRequest {
    #[schemars(
        description = "The code a refusal names, as in `rahti[RAHTI_STATE_FIELD]`: \"RAHTI_STATE_FIELD\". Omit it to list every code."
    )]
    code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RahtiMcp {
    project: Project,
    #[expect(dead_code, reason = "read by the `tool_handler` expansion")]
    tool_router: ToolRouter<Self>,
}

impl RahtiMcp {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            tool_router: Self::tool_router(),
        }
    }

    fn tool_result(result: Result<Value, String>) -> Result<Json<Value>, ErrorData> {
        result
            .map(Json)
            .map_err(|message| ErrorData::internal_error(message, None))
    }
}

#[tool_router]
impl RahtiMcp {
    #[tool(description = "Summarize the Rahti project and its authentication boundaries")]
    fn project_summary(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.summary())
    }

    #[tool(description = "List generated page and API routes")]
    fn list_routes(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.routes())
    }

    #[tool(description = "List application components and their component-owned RPCs")]
    fn list_components(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.components())
    }

    #[tool(
        description = "Read RPC contracts: parameters, the TypeScript shape of each payload and response, source locations, auth requirements, transports, and explicit checking limits"
    )]
    fn list_rpcs(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.rpcs())
    }

    #[tool(
        description = "List WebSocket endpoints, including whether each handshake requires a session"
    )]
    fn list_sockets(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.sockets())
    }

    #[tool(
        description = "List background jobs: parameters, retry policy, source location, and the exact call that enqueues each one"
    )]
    fn list_jobs(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.jobs())
    }

    #[tool(
        description = "Is the dev server running the current source? Answers `ok` (what `cargo rahti status` exits with) and `failures`, running, url, stale, changedFiles, patchedFiles (template edits applied without replacing the server), build (the compiler's output when the source does not compile), the browser report, job health and recent job failures, the size of cargo's build output as last measured, `notes` that fail nothing (pages nothing loaded under this boot, a page that was not painted while tested, a large build output), and what to do next. Run `cargo rahti restart` when stale"
    )]
    fn server_status(&self) -> Result<Json<Value>, ErrorData> {
        Ok(Json(self.project.server_status()))
    }

    #[tool(
        description = "What browsers reported to the current server boot: routes that really loaded, with error and warning counts, each route's `visibility` and whether an animation frame has run (`animationFrame`); `problems`, one per distinct error (errors first) with its `count`, `routes`, the `file.rs:line` its code was written at (`at`, in file and line order; `atAmbiguous` when there is more than one place and nothing says which ran; `blockAt`, where the block the runtime named starts, for a problem with no `at`; `calledFrom` for the binding that called a script line) and the failing `expression`; `unresolved`, routes that reported an error before the last restart and have not been loaded since; `coverage`, the manifest's pages with those nothing loaded under this boot (`untested`), which proves nothing about them, and those that only ever answered with a redirect (`redirected`, each with where it went); `notes` (`untested`, `redirected`, and `no-frame` for a route that was not painted while tested); and the calls a page made through a simulated native bridge (`?rahti-native=android`)"
    )]
    fn browser_status(&self) -> Result<Json<Value>, ErrorData> {
        Ok(Json(self.project.browser_status()))
    }

    #[tool(description = "List configured SeaORM backend, model files, and migration files")]
    fn list_database_artifacts(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.database_artifacts())
    }

    #[tool(description = "Read the public agent-facing service description from /llms.txt")]
    fn site_info(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.site_info())
    }

    #[tool(description = "Validate generated manifest references without changing the project")]
    fn validate_manifest(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.validate())
    }

    #[tool(
        description = "Read one section of the Rahti convention documents instead of a whole file. Give `topic` (a heading) or `query` (words to find), optionally `document`; with no arguments, returns every document's headings. The answer is the section's text, its file and line, its subsections, and other matching headings; when no section holds every word of a `query`, `nearest` names the closest sections and no text is returned. The same answer as `cargo rahti docs`."
    )]
    fn docs(
        &self,
        Parameters(request): Parameters<ConventionRequest>,
    ) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.convention(
            request.document.as_deref(),
            request.topic.as_deref(),
            request.query.as_deref(),
        ))
    }

    #[tool(
        description = "Explain a RAHTI_ code from a compile error: what the rule is, a wrong form beside the right one, and the convention section that teaches it. With no code, lists every code."
    )]
    fn explain(
        &self,
        Parameters(request): Parameters<ExplainRequest>,
    ) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(Ok(self.project.explain(request.code.as_deref())))
    }

    #[tool(description = "Read the newest bounded entries from .rahti/dev.log")]
    fn recent_diagnostics(
        &self,
        Parameters(request): Parameters<DiagnosticsRequest>,
    ) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.recent_diagnostics(request.limit))
    }
}

#[tool_handler]
impl ServerHandler for RahtiMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_instructions(self.project.server_instructions())
    }

    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListResourcesResult, ErrorData>> + Send + '_ {
        let conventions = self.project.convention_resources();
        async move {
            let mut resources = vec![
                Resource::new("rahti://project/config", "Rahti project configuration")
                    .with_mime_type("application/json"),
                Resource::new(
                    "rahti://project/manifest",
                    "Generated Rahti project manifest",
                )
                .with_mime_type("application/json"),
            ];
            if self.project.has_site_info() {
                resources.push(
                    Resource::new("rahti://site/llms", "Public agent-facing site information")
                        .with_mime_type("text/plain"),
                );
            }
            resources.extend(
                conventions
                    .map_err(|message| ErrorData::internal_error(message, None))?
                    .into_iter()
                    .map(|(uri, name, _)| {
                        Resource::new(uri, format!("Rahti convention: {name}"))
                            .with_mime_type("text/markdown")
                    }),
            );
            Ok(ListResourcesResult::with_all_items(resources))
        }
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let contents = self
            .project
            .read_resource(&request.uri)
            .map_err(|message| ErrorData::resource_not_found(message, None))?;
        Ok(ReadResourceResult::new(vec![ResourceContents::text(contents, request.uri)]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::{ServiceExt, model::ReadResourceRequestParams};

    #[test]
    fn advertises_read_only_tools_and_resources() {
        let fixture = project::test_project();
        let server = RahtiMcp::new(fixture.project.clone());
        let info = server.get_info();
        assert!(info.capabilities.tools.is_some());
        assert!(info.capabilities.resources.is_some());
        assert!(info.instructions.unwrap().contains("never reads .env"));
    }

    #[tokio::test]
    async fn serves_tools_and_resources_over_the_mcp_protocol() {
        let fixture = project::test_project();
        let server = RahtiMcp::new(fixture.project.clone());
        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server_task = tokio::spawn(async move {
            server
                .serve(server_transport)
                .await
                .unwrap()
                .waiting()
                .await
                .unwrap();
        });
        let client = ().serve(client_transport).await.unwrap();

        let tools = client.list_all_tools().await.unwrap();
        assert!(tools.iter().any(|tool| tool.name == "list_rpcs"));
        assert!(tools.iter().any(|tool| tool.name == "recent_diagnostics"));
        for tool in [
            "list_jobs",
            "server_status",
            "browser_status",
            "docs",
            "explain",
        ] {
            assert!(tools.iter().any(|t| t.name == tool), "{tool}");
        }

        let resources = client.list_all_resources().await.unwrap();
        assert!(
            resources
                .iter()
                .any(|resource| resource.uri == "rahti://project/manifest")
        );
        let manifest = client
            .read_resource_once(ReadResourceRequestParams::new("rahti://project/manifest"))
            .await
            .unwrap();
        match manifest {
            rmcp::model::ReadResourceResponse::Complete(result) => {
                assert!(!result.contents.is_empty());
            }
            _ => panic!("manifest resource unexpectedly requested client input"),
        }

        client.cancel().await.unwrap();
        server_task.await.unwrap();
    }
}

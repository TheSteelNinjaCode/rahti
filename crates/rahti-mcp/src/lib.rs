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
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ContextRequest {
    #[schemars(description = "Project alias from list_projects, default main. Never a path.")]
    project: Option<String>,
    #[schemars(
        description = "capabilities, task, budget, verification, impact, route (default), brief, file, component, rpc, socket, job, table, diagnose, database-history, exercise or history (local stdio) or summary"
    )]
    kind: Option<String>,
    #[schemars(
        description = "Concrete route such as /orders/7, route pattern, or exact symbol name. Use a project-relative file for impact. Omit for capabilities, verification, diagnose, exercise, history or summary."
    )]
    target: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DiagnosticsRequest {
    #[schemars(description = "Number of newest JSONL entries to return (1-200; default 50)")]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
struct ExplainRequest {
    #[schemars(
        description = "The code a refusal names, as in `rahti[RAHTI_STATE_FIELD]`: \"RAHTI_STATE_FIELD\". Omit it to list every code."
    )]
    code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RahtiMcp {
    project: Project,
    additional: BTreeMap<String, Project>,
    #[expect(dead_code, reason = "read by the `tool_handler` expansion")]
    tool_router: ToolRouter<Self>,
}

impl RahtiMcp {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            additional: BTreeMap::new(),
            tool_router: Self::tool_router(),
        }
    }

    /// Only the stdio launcher supplies additional roots. Tool calls never
    /// add projects or change a shared active project.
    #[cfg(feature = "stdio")]
    pub fn add_project(&mut self, alias: String, project: Project) -> Result<(), String> {
        if alias.is_empty()
            || alias == "main"
            || !alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || self.additional.contains_key(&alias)
        {
            return Err(format!(
                "Invalid or duplicate project alias {alias:?}. Use letters, digits, - or _ and reserve main for --project."
            ));
        }
        self.additional.insert(alias, project);
        Ok(())
    }

    fn lookup(&self, request: ContextRequest) -> Result<Value, String> {
        let alias = request.project.as_deref().unwrap_or("main");
        let project = if alias == "main" {
            &self.project
        } else {
            self.additional.get(alias).ok_or_else(|| {
                format!("Unknown project {alias:?}. Use list_projects for configured aliases.")
            })?
        };
        let kind = request.kind.as_deref().unwrap_or("route");
        let target = request.target.as_deref();
        let mut result = match (kind, target) {
            ("task", Some(query)) => {
                rahti_build::context::task(project.root(), &project.manifest()?, query)?
            }
            ("budget", Some(query)) => rahti_build::context::budget(
                project.root(),
                &project.manifest()?,
                &query.split_whitespace().collect::<Vec<_>>(),
            )?,
            ("capabilities", None) => project.capabilities(),
            ("verification", None) | ("impact", Some(_)) => {
                rahti_build::context::verification(project.root(), &project.manifest()?, target)?
            }
            ("summary", None) => project.summary()?,
            ("database-history", None) => project.database_history()?,
            ("exercise" | "history", None) => project.exercise(kind == "history")?,
            ("brief", Some(path)) => rahti_build::context::brief(&rahti_build::context::route(
                &project.manifest()?,
                path,
                &project.server_status(),
            )?),
            ("diagnose", None) => {
                rahti_build::context::diagnose(&project.manifest()?, &project.server_status())?
            }
            ("route", Some(path)) => {
                rahti_build::context::route_at(project.root(), &project.manifest()?, path)?
            }
            ("file" | "component" | "rpc" | "job" | "socket" | "table", Some(name)) => {
                rahti_build::context::inspect(&project.manifest()?, kind, name)?
            }
            _ => {
                return Err(
                    "Check kind capabilities without a target for supported queries. Use a project-relative file for impact."
                        .into(),
                );
            }
        };
        result["project"] = Value::String(alias.to_owned());
        Ok(result)
    }

    fn tool_result(result: Result<Value, String>) -> Result<Json<Value>, ErrorData> {
        result
            .map(Json)
            .map_err(|message| ErrorData::invalid_params(message, None))
    }
}

#[tool_router]
impl RahtiMcp {
    #[tool(
        description = "Configured project aliases for context. Other tools and resources always use main."
    )]
    fn list_projects(&self) -> Json<Value> {
        Json(
            serde_json::json!({"default":"main","projects":std::iter::once("main").chain(self.additional.keys().map(String::as_str)).collect::<Vec<_>>()}),
        )
    }

    #[tool(
        description = "Use task with route or symbol keywords, budget with a target like /orders document queries=2. Use kind capabilities to discover support, impact with a source file for affected routes and verification without a target for all routes. Inspect one route with layouts, components, script bindings, RPC and socket contracts, awaited serverCalls, page performance, database candidates, observed query counts, durations and browser evidence, or one named declaration. Use kind table for schema and usage evidence. Use kind diagnose for missing evidence and performance findings. Use brief for a compact route index. Local stdio exposes database-history for explicit snapshots, exercise for the last shared summary and history for comparisons. Project is an alias from list_projects."
    )]
    fn context(
        &self,
        Parameters(request): Parameters<ContextRequest>,
    ) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.lookup(request))
    }

    #[tool(description = "Summarize the Rahti project and its authentication boundaries")]
    fn project_summary(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.summary())
    }

    #[tool(description = "List generated page and API routes")]
    fn list_routes(&self) -> Result<Json<Value>, ErrorData> {
        Self::tool_result(self.project.routes())
    }

    #[tool(
        description = "List component functions: kind (client or server), the tag each is written as, the key a runtime message names it by, location, Rust parameters (a client component's props), the props it reads, the props a caller must pass, and the file's RPC names"
    )]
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
        description = "List WebSocket arguments, browser send and receive shapes, named types, contract gaps, locations and authentication"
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
        description = "Is the dev server running the current source? Answers `ok` (what `cargo rahti status` exits with) and `failures`, running, url, stale, changedFiles, patchedFiles (template edits applied without replacing the server), build (the compiler's output when the source does not compile), the browser report, page timings by route and mode, job health and recent job failures, the size of cargo's build output as last measured, `notes` that fail nothing (pages nothing loaded under this boot, a page that was not painted while tested, a large build output), and what to do next. Run `cargo rahti restart` when stale"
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

    #[tool(
        description = "List SeaORM backend, model and migration files, declared tables, relations, indexes and direct usage candidates"
    )]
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

    #[cfg(feature = "stdio")]
    #[test]
    fn context_projects_are_explicit_and_do_not_switch_the_default() {
        let fixture = project::test_project();
        let project = fixture.project.clone();
        let mut server = RahtiMcp::new(project.clone());
        assert!(server.add_project("main".into(), project.clone()).is_err());
        assert!(
            server
                .add_project("../app".into(), project.clone())
                .is_err()
        );
        server
            .add_project("example".into(), project.clone())
            .unwrap();
        assert!(server.add_project("example".into(), project).is_err());
        let request = |alias: Option<&str>| ContextRequest {
            project: alias.map(str::to_owned),
            kind: Some("rpc".into()),
            target: Some("rename".into()),
        };
        assert!(server.lookup(request(Some("../app"))).is_err());
        let answer = server.lookup(request(Some("example"))).unwrap();
        assert_eq!(answer["project"], "example");
        assert_eq!(answer["matches"][0]["name"], "rename");
        assert_eq!(server.lookup(request(None)).unwrap()["project"], "main");
        let query = |kind: &str, target: Option<&str>| {
            server.lookup(ContextRequest {
                project: Some("example".into()),
                kind: Some(kind.into()),
                target: target.map(str::to_owned),
            })
        };
        let c = query("capabilities", None).unwrap();
        assert_eq!(c["transport"], "stdio-local");
        assert!(
            c["queries"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("database-history"))
        );
        let task = query("task", Some("account rename")).unwrap();
        assert_eq!(task["routes"][0]["pattern"], "/account");
        assert!(query("budget", None).is_err());
        assert!(query("impact", None).is_err());
        assert!(query("verification", Some("file")).is_err());
        let report = query("impact", Some("src/app/account/page.rs")).unwrap();
        assert_eq!(report["routes"][0]["pattern"], "/account");
        assert_eq!(report["project"], "example");
    }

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
            "context",
            "list_projects",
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

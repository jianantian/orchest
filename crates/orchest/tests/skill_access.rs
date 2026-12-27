//! Host-facing tool visibility and invocation checks, using a real agent run.
use async_trait::async_trait;
use orchest::{
    events::RuntimeEvent,
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent,
    },
    run::{AgentConfig, AgentRun, RunOutcome, SkillDisclosure, SkillToolPolicy},
    tool::{builtin::ReadFileTool, registry::ToolRegistry, ToolDef},
};
use serde_json::json;
use std::{
    fs,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

#[derive(Default)]
struct Probe {
    requests: Mutex<Vec<(Vec<String>, String)>>,
    invoke: bool,
    delegate: bool,
}
#[async_trait]
impl ModelAdapter for Probe {
    fn provider_name(&self) -> &str {
        "fixture"
    }
    fn model_name(&self) -> &str {
        "fixture"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        let mut names: Vec<_> = tools.iter().map(|t| t.name.clone()).collect();
        names.sort();
        let mut requests = self.requests.lock().unwrap();
        requests.push((names, serde_json::to_string(messages).unwrap()));
        let actions = if self.delegate {
            vec![("delegate", json!({"input":"work"}))]
        } else {
            vec![
                ("load_skill", json!({"name":"selected"})),
                ("load_skill", json!({"name":"selected","path":"guide.txt"})),
                ("read_file", json!({"path":"outside"})),
                ("run_script", json!({})),
                ("load_skill", json!({"name":"private"})),
                (
                    "load_skill",
                    json!({"name":"selected","path":"../private/guide.txt"}),
                ),
            ]
        };
        let idx = requests.len() - 1;
        let calls = self.invoke && idx < actions.len();
        let content = if calls {
            let (name, input) = actions.into_iter().nth(idx).unwrap();
            vec![ContentBlock::ToolUse {
                id: format!("call-{idx}"),
                name: name.into(),
                input,
            }]
        } else {
            vec![ContentBlock::Text("done".into())]
        };
        Ok(ModelResponse {
            content,
            stop_reason: if calls {
                StopReason::ToolUse
            } else {
                StopReason::EndTurn
            },
            usage: Default::default(),
            option_adjustments: vec![],
        })
    }
}

fn fixture() -> (tempfile::TempDir, AgentConfig) {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["selected", "private"] {
        let dir = tmp.path().join(name);
        fs::create_dir(&dir).unwrap();
        let manifest = format!(
            "---
name: {name}
description: {name}-summary
bundled_tools:
  - name: run_script
    description: example
    executable: bash
    script: task.sh
---
{name}-body"
        );
        fs::write(dir.join("SKILL.md"), manifest).unwrap();
        fs::write(dir.join("guide.txt"), format!("{name}-guide")).unwrap();
        fs::write(dir.join("task.sh"), "echo '{{}}'").unwrap();
    }
    let config = AgentConfig::builder("host", "fixture")
        .skills_dir(tmp.path().display().to_string())
        .allowed_skills(vec!["selected".into()])
        .skill_tool_policy(SkillToolPolicy::LoadOnly)
        .skills_strict(true)
        .build()
        .unwrap();
    (tmp, config)
}

async fn run(cfg: AgentConfig, registry: ToolRegistry, invoke: bool) -> (Arc<Probe>, Vec<String>) {
    let model = Arc::new(Probe {
        delegate: registry.contains("delegate"),
        invoke,
        ..Default::default()
    });
    let (handle, mut stream) = AgentRun::start(cfg, "start".into(), model.clone(), registry);
    let mut failed = vec![];
    while let Some(event) = stream.recv().await {
        if let RuntimeEvent::ToolCallFailed { error, .. } = event {
            failed.push(error.code.unwrap_or_default());
        }
    }
    assert!(
        matches!(handle.outcome(), Ok(RunOutcome::Completed { .. })),
        "{:?} {failed:?}",
        handle.outcome()
    );
    (model, failed)
}

#[tokio::test]
async fn selected_knowledge_is_available_without_implicit_file_or_script_tools() {
    let (_tmp, cfg) = fixture();
    let cfg: AgentConfig = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
    let (model, failed) = run(cfg, ToolRegistry::new(), true).await;
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 7);
    assert_eq!(requests[0].0, ["load_skill"]);
    assert!(requests[0].1.contains("selected-summary"));
    assert!(!requests[0].1.contains("selected-body"));
    assert!(requests[1].1.contains("selected-body") && requests[2].1.contains("selected-guide"));
    assert!(
        !requests[6].1.contains("private-summary")
            && !requests[6].1.contains("private-guide")
            && !requests[6].1.contains("private-body")
    );
    assert_eq!(
        failed,
        ["NOT_FOUND", "NOT_FOUND", "UNKNOWN_SKILL", "PATH_TRAVERSAL"]
    );
}

#[tokio::test]
async fn explicit_host_tools_survive_and_stricter_limits_win() {
    let (_tmp, mut cfg) = fixture();
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(ReadFileTool::new())).unwrap();
    let (model, _) = run(cfg.clone(), reg.clone(), false).await;
    assert_eq!(
        model.requests.lock().unwrap()[0].0,
        ["load_skill", "read_file"]
    );
    cfg.runtime.allowed_tools = Some(vec![]);
    let (model, _) = run(cfg.clone(), reg, false).await;
    assert!(model.requests.lock().unwrap()[0].0.is_empty());
    assert!(!model.requests.lock().unwrap()[0]
        .1
        .contains("selected-summary"));
    cfg.runtime.allowed_tools = None;
    let mut empty = cfg.clone();
    empty.skills.allowed = Some(vec![]);
    cfg.skills.disclosure = SkillDisclosure::Off;
    for c in [cfg, empty] {
        let (model, _) = run(c, ToolRegistry::new(), false).await;
        assert!(model.requests.lock().unwrap()[0].0.is_empty());
        assert!(!model.requests.lock().unwrap()[0]
            .1
            .contains("selected-summary"));
    }
}

#[tokio::test]
async fn child_loader_is_scoped_to_the_child() {
    let (_tmp, cfg) = fixture();
    let child = Arc::new(Probe {
        invoke: true,
        ..Default::default()
    });
    let delegate = cfg
        .as_tool("delegate", "work")
        .model(child.clone())
        .registry(ToolRegistry::new())
        .build()
        .unwrap();
    let mut registry = ToolRegistry::new();
    registry.register(delegate).unwrap();
    let parent = AgentConfig::builder("parent", "fixture").build().unwrap();
    let (model, failures) = run(parent, registry, true).await;
    assert!(failures.is_empty(), "{failures:?}");
    for (tools, prompt) in model.requests.lock().unwrap().iter() {
        assert_eq!(tools, &["delegate"]);
        assert!(!prompt.contains("selected-summary"));
    }
    let requests = child.requests.lock().unwrap();
    assert_eq!(requests[0].0, ["load_skill"]);
    assert!(requests[2].1.contains("selected-guide"));
    assert!(requests.last().unwrap().1.contains("unknown skill"));
    assert!(!requests.last().unwrap().1.contains("private-guide"));
}

#[cfg(unix)]
#[tokio::test]
async fn load_only_skips_linked_directories_and_manifests() {
    use std::os::unix::fs::symlink;
    let (base, mut cfg) = fixture();
    let other = tempfile::tempdir().unwrap();
    let selected = base.path().join("selected");
    symlink(&selected, other.path().join("alias")).unwrap();
    let linked = other.path().join("linked");
    fs::create_dir(&linked).unwrap();
    symlink(selected.join("SKILL.md"), linked.join("SKILL.md")).unwrap();
    cfg.skills.dir = Some(other.path().display().to_string());
    cfg.skills.strict = false;
    let (model, _) = run(cfg, ToolRegistry::new(), false).await;
    let requests = model.requests.lock().unwrap();
    assert!(requests[0].0.is_empty());
    assert!(!requests[0].1.contains("selected-summary"));
}

#[test]
fn old_configs_keep_full_registration_and_invalid_policy_is_rejected() {
    let (_, config) = fixture();
    let mut value = serde_json::to_value(config).unwrap();
    value["runtime"]
        .as_object_mut()
        .unwrap()
        .remove("skill_tool_policy");
    let old: AgentConfig = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(old.runtime.skill_tool_policy, SkillToolPolicy::Full);
    value["runtime"]["skill_tool_policy"] = json!("unknown");
    assert!(serde_json::from_value::<AgentConfig>(value).is_err());
}

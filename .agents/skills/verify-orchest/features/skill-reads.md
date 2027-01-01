# Skill reads

## Sub-features

Read registered skill content and an ordinary file.

## How to get to it (user POV)

Register a skill path with `ReadFileTool::register_skill`. Execute the tool with an event channel.

## Driving it with Cargo

Run both commands.

```bash
cargo test -p orchest --test e2e_validation e2e_skill_content_read_event -- --exact
cargo test -p orchest --test e2e_validation e2e_read_file_known_risk_boundary_is_visible -- --exact
```

Expect `SkillContentRead` for `demo_skill`. The ordinary file returns its contents without that event.

## Gotchas

The fixture creates a temporary file. Event attribution does not restrict file access.

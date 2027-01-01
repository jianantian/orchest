# 按名称授权 Skill

[0.6.0](../releases/0.6.0.md) 已支持这项配置。使用 0.5.0 或更早版本的运行端仍需保留原有工具名单。

宿主决定允许哪些知识包、哪些工具以及可信的资源目录。Orchest 分别控制名称选择、渐进披露和工具注册。只需要查询资料时，可以这样配置。

```rust
use orchest::run::{AgentConfig, SkillToolPolicy};

let config = AgentConfig::builder("worker", "anthropic/claude-sonnet-4-6")
    .skills_dir("/srv/skills")
    .allowed_skills(vec!["review".into()])
    .skill_tool_policy(SkillToolPolicy::LoadOnly)
    .build()?;
```

Python 在 Agent 构造时传入 `skills_dir="/srv/skills", allowed_skills=["review"], skill_tool_policy="load_only"`。Node 传入 `skillsDir: "/srv/skills", allowedSkills: ["review"], skillToolPolicy: "load_only"`。

- 名单按清单声明的名称匹配。省略名单允许所有发现的包，空名单不披露任何包。同名包按目录顺序取首个，建议宿主在安装时禁止重名。
- 默认 `full` 延续通用读取和包内工具注册行为。仅设置名称名单或关闭披露不能关闭这两类工具。`load_only` 只为选中的包注册 `load_skill`。关闭披露或没有符合条件的包时，不添加任何工具。
- 模型先看到名称和简介，再按名称请求正文或包内文件。包内可读文件包括脚本源文件。不要在里面存放密钥。扫描跳过链接子目录及链接清单，读取会检查规范路径。宿主应使用受控、不可被并发替换的目录。此策略不提供进程隔离。
- 显式绑定的工具（包括文件读取和 MCP 工具）仍由宿主授权。Rust 的 `allowed_tools` 继续限制最终名单，排除 `load_skill` 时也会隐藏简介。委派时分别配置子运行及其工具，父运行仍可能从子运行结果得到正文。
- 在当前注册表中不存在的工具返回 `NOT_FOUND`，未选的包返回 `UNKNOWN_SKILL`，访问包外现存文件返回 `PATH_TRAVERSAL`。只向日志导出错误类别，原始错误可能含有路径。

## galac 接入验证

在 galac 主线 `628f0910c` 的隔离快照中，将三个直接依赖固定到 crates.io 的 `=0.6.0`。给 Profile 现有的 `allowed_skills` 增加 `.skill_tool_policy(SkillToolPolicy::LoadOnly)` 后，可以移除 start 中遍历工具、追加加载器和求交集的逻辑。仅升级依赖和启用该策略两组均通过同名的 24 项代理单测和 18 项集成测试。详见[正式制品验收](../iteration/sdk-productization/issues/010-registry-060/spec.md)。

可用 `cargo test -p orchest --test skill_access` 检查父子请求和越权派发。`bash scripts/verify-sdk.sh` 安装本地 Python 和 Node 制品并检查回环 HTTP 请求。以上验证不调用付费模型。

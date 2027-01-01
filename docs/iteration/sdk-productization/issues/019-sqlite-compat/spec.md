# P3.1 补充 · SQLite 宿主兼容性

[#502](https://github.com/jianantian/orchest/issues/502) · [计划](plan.md) · [冲突复现](../018-committed-results/verification.md)

## 背景

galac 现有 SQLx 0.9.0 使用 libsqlite3-sys 0.37。SDK 的可选驱动需要 0.28，Cargo 不能在同一可执行文件内链接两个 sqlite3。

## 目标与范围

对齐内置 Session 与证据库的驱动版本。保留原有公开契约、可选功能、存储格式和 Rust 版本要求。验证下游迁移，说明直接依赖旧驱动的消费者需要协调升级。

## 验收条件

- [x] galac 隔离消费者同时启用 SQLx 和内置存储，依赖树仅有一个 SQLite 原生链接。通过实际启动入口执行并重开读取。
- [x] 覆盖已发布版本创建的文件、结果与实例身份、负数与异常计数，损坏数据不会变成合法位置。验证可选证据库与恢复契约。
- [x] 同步候选消费者配置与指南。核对默认路径、完整工作区、三端安装检查及 MSRV。

## 结果

- 以 galac 628f0910c 的隔离副本及 P3.1 的本地脚本模型为基线，保留 SQLx 0.9.0，按 [P3.1 接入记录](../018-committed-results/verification.md)升级三个直接依赖并链接本分支，同时启用 sqlite-session、session-evidence。用内置文件存储运行 multivac::start，galac-server 的 agents 测试 25 项通过，其中新增探针覆盖 Raw、Summary、Split 三组。cargo tree -i libsqlite3-sys 显示驱动和 SQLx 使用同一版本 0.37.0。宿主实际仓库未修改。
- 三端按 [升级脚本](../../../../../scripts/sdk-candidate/upgrade.sh)在各自进程复验。复用已安装的公开旧包创建会话，另加 0.7.0 为升级起点。0.4.0 六组，0.5.0、0.6.0、0.7.0 各七组，合计 27 组。等待、更正、派发后异常退出、拒绝、取消、权限变化、可用时的受管上下文均通过，外部执行次数与预期一致。
- 另用 0.7.0 写入的三份双回答数据库在本地候选 Rust、wheel、npm 中重开。结果、实例与确认位置匹配，三个原文件读取前后 SHA-256 一致。用旧 wheel 建立的独立证据库经候选 wheel 重开，适配器失败和重试成功的四条尝试元数据逐条相同。
- 本机 Rust 1.87.0 按 CI 的八个发布包运行全功能检查。稳定版分别检查默认配置、两个可选功能和组合，运行工作区 Clippy、证据与会话测试。SDK 版本号沿用开发基线，以上新驱动结果不代表 0.7.0 正式包已支持 SQLx 共存。

# SDK 稳定维护与使用反馈

[成熟度首轮](../sdk-maturity/prd.md)已由 [#515](https://github.com/jianantian/orchest/pull/515) 合入。稳定基线为 [0.9.0](../../releases/0.9.0.md)。

维护目标是让宿主在自己的版本节奏下完成接入、升级和恢复。优先处理错误交付、权限、兼容和恢复问题。一般接入反馈先用正式包复现，在能解决问题的最小范围内补文档、示例、测试或修复。以[整体验收表](../sdk-maturity/prd.md#3-整体验收表)核对收益和回退风险。按事项结束，不设固定发版日期。

- [#528 自部署协议绑定](issues/001-explicit-binding/spec.md)已完成[两版公开包对照](issues/001-explicit-binding/results.md)。
- [自动反馈](../sdk-feedback/prd.md)优先复用宿主运行与验收事实。[人工反馈](../../../README.md#sdk-feedback)补充接入体验和问题背景。

[统一发布 0.10.0](issues/006-release-0100/spec.md) 覆盖从 0.8.0 和 0.9.0 直接升级。

## 失败后的恢复证据

- [#536 隔离请求](issues/002-model-failures/spec.md)和 [#537 工具批次](issues/003-tool-rejections/spec.md)在原有失败事件与根结果中提供可选诊断。宿主继续负责恢复策略、对账和授权披露。
- Rust 枚举字段增加影响显式构造和完整解构。升级时按[迁移步骤](../../releases/0.9.0.md#迁移步骤)更新调用方。

## 稳定版本

[0.9.0 发布准备](issues/004-release-090/spec.md)将自部署、诊断、恢复和本地反馈一起验证。[正式包复验](issues/005-registry-090/spec.md)记录公开安装结果和下游限制。

[统一发布 0.11.0](issues/007-release-0110/spec.md) 包含流式转写修复和阿里云 ASR 能力更新。

# 008 实施步骤

## 先读文件

[PRD](../../prd.md)、[详细设计](../../design.md)、[本任务规格](./spec.md)及[总计划](../../plan.md)中对应的前置任务。核对下列文件的现有实现和测试。

## 变更文件与依赖

依赖 001 和 002，独立发布。修改 `orchest-provider` 和对应 tier。显式异步调用返回拥有型记录，标明范围和来源。保持静态 Registry 与正常调用独立。

## 步骤

1. 确认有独立需求和支持枚举的服务后再启动。
2. 独立实现按需发现，不引入全局目录、排序或默认选择。
3. 模拟空结果、超时和不支持，核对显式调用链的网络请求数量。
4. 逐项核对[验收条件](./spec.md)，在关联 issue 记录验证命令和结果。

## 复验

[关联 issue #389](https://github.com/jianantian/orchest/issues/389) · [公开示例](../../../../../crates/orchest-provider/README.md#list-models-for-one-account)

```sh
cargo test -p orchest-provider --features llm --test discovery --test chat_routes -- --nocapture --test-threads=1
cargo test -p orchest-provider --no-default-features --lib
```

本地 HTTP 服务按页检查方法、路径、游标和账号。计时从调用前开始，包含本地往返及解码，排除客户端构造。OpenAI 用两个密钥各请求一页，Anthropic 连续两页。读取结束后再次调用不建立连接。Chat 测试先返回不含目标 ID 的列表或让列表超时，随后同一端点只接受携带原始 ID 的 POST。测试不需要供应商密钥。

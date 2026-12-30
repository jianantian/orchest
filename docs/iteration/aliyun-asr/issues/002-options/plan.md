## 阅读
CONVENTIONS.md、docs/adr/0006*、crates/orchest-provider/src/asr.rs 和两种阿里云适配器。

## 修改与步骤
1. 在 orchest-protocol/src/descriptor.rs 与 orchest-provider-core/src/catalog.rs 扩展能力名与查询。
2. 在 orchest-provider-core/src/aliyun_asr.rs 共享语言映射和上游错误转换，在 HTTP 和流式适配器按模型声明能力，普通参数透传。
3. 更新 docs/guide、SDK 变更日志和下游调用示例，验证合法请求和错误，运行 scripts/verify.sh。

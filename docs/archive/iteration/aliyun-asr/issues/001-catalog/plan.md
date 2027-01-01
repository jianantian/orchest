## 阅读
CONVENTIONS.md、docs/adr/0006*、crates/orchest-provider/src/asr.rs 和两种阿里云适配器。

## 修改与步骤
1. 在 orchest-provider-{stream,http}/src/catalog/asr.rs 添加模型记录。
2. 在 orchest-provider/tests 验证模型发现、构建、模式及价格。
3. 在 orchest-provider-stream/src/asr/aliyun.rs 验证 Message 单句事件并更新变更日志。

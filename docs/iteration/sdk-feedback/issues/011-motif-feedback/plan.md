# #558 · 实施计划

阅读 F3 计划、#557 的单窗契约与日报、Motif 6581bb9 的 src/feedback.rs、src/routes.rs 及 docs/orchest-feedback.md。

1. 在 examples/sdk-maturity 抽出共用的累计观察处理，保留 Murmur 投影。用独立模块解析 Motif 快照。
2. 扩展登记与接收校验、日报和测试。核对关闭、缺费、原稿回退、采样漂移和重传。
3. 用隔离的实际发布器联验。更新接入手册、路线图与结果，运行预合并检查。

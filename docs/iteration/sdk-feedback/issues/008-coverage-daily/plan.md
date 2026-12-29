# F3.2 实施顺序

阅读 [F3–F4 口径](../../feedback-loop.md)、[同机接收](../007-local-relay/results.md)、examples/sdk-maturity 下的 feedback_store.py、feedback_relay.py 和反馈窗口契约。

1. 在 feedback_store.py 复用固定时间范围的窗口聚合，为迟到和更新保留本地接收时间，兼容既有窗口。
2. 在 feedback_daily.py 和 feedback_relay.py 生成私有 JSON 与短日报，复用授权锁和清理操作，支持同口径日期对照。
3. 加入 test_feedback_daily.py 固定时钟回放，扩展 feedback_galac.py 隔离验收，复核停止与删除。
4. 更新操作手册、反馈 PRD 和路线图，记录实际结果与缺口。

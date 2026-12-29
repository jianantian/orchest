# F3.0 实施

阅读 [反馈计划](../../feedback-loop.md)、[本机指南](../../../../guide/feedback.md) 与 examples/sdk-maturity 的反馈脚本。

1. 从 feedback_pull.py 提取逐窗校验，沿用 feedback_report.py 的终态与接纳口径。
2. 在同目录增加 feedback_contract.py、合成输入及单测，约束来源、版本、修订与任务判定。对接点写入示例说明。
3. 用无第三方依赖的 Python 运行新旧测试与回执演示，核对未知、误计与拒收行为。

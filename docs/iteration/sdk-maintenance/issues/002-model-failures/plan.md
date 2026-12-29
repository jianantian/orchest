# 实施

阅读 protocol/error、HTTP routing/bind、messages、responses、run/actor 和 outcome。

1. 在协议层定义有限错误投影。在 HTTP 层共用有界响应解析，用已锁定生态的 httpdate 解析标准 HTTP 日期，避免自行实现日期语法。
2. 在事件和根结果中透传可选诊断，保留现有 kind 和文本。更新语言声明、变更日志和指南。
3. 用本地假服务复验 HTTP、SSE、保密和旧格式，运行三端验证。

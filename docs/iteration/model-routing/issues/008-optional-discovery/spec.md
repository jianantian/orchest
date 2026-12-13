# 008 可选的在线发现

## 背景

在线枚举仅用于调用方主动获取信息，不是模型调用的前置依赖。

## 目标与范围

可选的在线发现。以[详细设计](../../design.md)为边界，不在 SDK 引入模型选型策略。

## 验收条件

- [x] 测试分页、空页、缺字段、鉴权失败、账号隔离、字段冲突和未知值。列表成功不能直接证明路由调用资格。
- [x] 用本地 OpenAI 和 Anthropic 列表服务验证基础与结构化数据。停服后重跑目录外调用，断言零列表请求。
- [x] 按页记录发现延迟与请求数。相同页数不多发请求，正常调用仍满足通用门槛。
- [x] 发现接口超时或未返回指定 ID 时，随后显式调用仍可发出，且不触发新的发现请求。

## 公开契约

Rust 的 `http` 功能通过 `orchest_provider::discovery` 提供 `ModelDiscovery::new(provider, api_key)?`。支持 `openai` 和 `anthropic`，默认访问各自的 `/v1/models`。可在读取第一页前用 `with_endpoint(url)?` 指定完整列表地址，用 `with_timeout(duration)` 设置单页超时。凭据由调用者显式提供，每次枚举新建实例。

`next_page().await?` 每次最多一次 GET，返回 `Option<ModelPage>`。空页也返回 Some，结束后返回 None。OpenAI 一页，Anthropic 以 has_more 和 last_id 推进 after_id。缺失或重复的继续游标、缺失 data 或空白 ID 返回 invalid_response。失败不推进。不得重定向或自动重试。

页面携带 provider、endpoint 及按供应商顺序排列的 models。账号范围由持有该实例的调用方关联，结果不含凭据。模型 ID 原样保留。缺失的可选信息保持未知，保留 Anthropic 结构化能力，远端同名字段不覆盖静态条目或显式配置。不根据列表推断调用权限、路由或价格。
